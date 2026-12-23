//! Окно «Фильтры сообщений» и заглушка на месте скрытого сообщения.

use crate::lang::tr;
use gpui_kit::{
    component::input::{Input, InputEvent, InputState},
    prelude::FluentBuilder as _,
    *,
};

use super::Cielgram;
use crate::{
    filters::Filters,
    privacy,
    theme::{self, c},
};

pub(super) struct FilterUi {
    pub list: std::rc::Rc<std::cell::RefCell<Filters>>,
    input: Entity<InputState>,
    open: bool,
    /// Новый фильтр — только для открытого чата.
    here: bool,
    error: Option<&'static str>,
}

impl FilterUi {
    pub fn new(window: &mut Window, cx: &mut Context<Cielgram>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Слово или /шаблон/, Enter", "Word or /pattern/, Enter")));
        cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.add_filter(window, cx);
            }
        })
        .detach();
        let file = crate::settings::dir().map(|d| d.join("filters.json"));
        Self { list: std::rc::Rc::new(std::cell::RefCell::new(Filters::load(file))), input, open: false, here: false, error: None }
    }
}

/// Пузырь вместо скрытого сообщения.
pub(super) fn placeholder(chat: i64, id: i32, weak: &WeakEntity<Cielgram>) -> Div {
    let weak = weak.clone();
    div().w_full().px_4().py_1().flex().child(
        div()
            .id(("hidden", id as usize))
            .px_3()
            .py_1()
            .rounded(px(theme::R_BUBBLE))
            .bg(c(theme::IN_BG))
            .text_sm()
            .text_color(c(theme::SUB))
            .cursor_pointer()
            .child(tr("Скрыто фильтром · показать", "Hidden by a filter · show"))
            .on_click(move |_, _, cx| {
                weak.update(cx, |this, cx| {
                    this.filters.list.borrow_mut().reveal(chat, id);
                    this.refilter(cx);
                })
                .ok();
            }),
    )
}

impl Cielgram {
    pub(super) fn open_filters(&mut self, cx: &mut Context<Self>) {
        self.settings_open = false;
        self.filters.open = true;
        self.filters.error = None;
        cx.notify();
    }

    /// Фильтры поменялись: высоты строк ленты могли измениться.
    fn refilter(&mut self, cx: &mut Context<Self>) {
        self.refresh_list(false, false, cx);
        cx.notify();
    }

    fn add_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pattern = self.filters.input.read(cx).value().to_string();
        let chat = self.selected.filter(|_| self.filters.here);
        let result = self.filters.list.borrow_mut().add(&pattern, chat);
        self.filters.error = result.err();
        if result.is_ok() {
            self.filters.input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.refilter(cx);
    }

    pub(super) fn filters_view(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.filters.open {
            return None;
        }
        let hide = privacy::on();
        let name = |id: i64| self.chats.iter().find(|ch| ch.id == id).map_or_else(|| tr("другой чат", "another chat").to_string(), |ch| privacy::chat_name(hide, ch));
        let rows: Vec<(String, String)> = self
            .filters
            .list
            .borrow()
            .list()
            .map(|f| (f.pattern.clone(), f.chat.map_or_else(|| tr("все чаты", "all chats").to_string(), name)))
            .collect();
        let empty = rows.is_empty();
        let rows = rows.into_iter().enumerate().map(|(i, (pattern, place))| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .py_1()
                .child(div().flex_1().min_w_0().truncate().text_color(c(theme::FG)).child(pattern))
                .child(div().max_w(px(140.)).truncate().text_xs().text_color(c(theme::SUB)).child(place))
                .child(
                    div()
                        .id(("filter-remove", i))
                        .px_2()
                        .rounded(px(8.))
                        .cursor_pointer()
                        .text_color(c(theme::SUB))
                        .hover(|s| s.bg(c(theme::DIALOG_ACTIVE)))
                        .child("✕")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.filters.list.borrow_mut().remove(i);
                            this.refilter(cx);
                        })),
                )
        });
        let rows: Vec<_> = rows.collect();
        let scope = |id: &'static str, label: &str, here: bool, cx: &mut Context<Self>| {
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded(px(theme::R_BUTTON))
                .text_sm()
                .cursor_pointer()
                .when(here == (self.filters.here && self.selected.is_some()), |d| d.bg(c(theme::DIALOG_ACTIVE)))
                .child(label.to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.filters.here = here;
                    cx.notify();
                }))
        };
        let mut scopes = div().flex().gap_2().child(scope("filter-all", tr("Во всех чатах", "In all chats"), false, cx));
        if self.selected.is_some() {
            scopes = scopes.child(scope("filter-here", tr("Только в открытом", "Only in the open one"), true, cx));
        }
        let card = div()
            .w(px(420.))
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .rounded(px(theme::R_PANEL))
            .bg(c(theme::PANEL))
            .border_1()
            .border_color(c(0x2a2c33))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(div().text_lg().text_color(c(theme::FG)).child(tr("Фильтры сообщений", "Message filters")))
                    .child(self.pill("filters-close", "✕", cx, |this, _, cx| {
                        this.filters.open = false;
                        cx.notify();
                    })),
            )
            .child(div().text_xs().text_color(c(theme::SUB)).child(tr("Чужие сообщения с этими словами прячутся только на этом компьютере. Шаблон — регулярное выражение между косыми чертами.", "Messages from others with these words are hidden on this computer only. A pattern is a regular expression between slashes.")))
            .child(div().px_3().py_1().rounded(px(theme::R_BUTTON)).bg(c(theme::COMPOSE)).child(Input::new(&self.filters.input).appearance(false).bordered(false)))
            .child(scopes)
            .children(self.filters.error.map(|e| div().text_sm().text_color(c(theme::RED)).child(e)))
            .child(
                div()
                    .id("filter-list")
                    .max_h(px(260.))
                    .overflow_y_scroll()
                    .children(empty.then(|| div().text_sm().text_color(c(theme::SUB)).child(tr("Фильтров пока нет", "No filters yet"))))
                    .children(rows),
            );
        let backdrop = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(0., 0., 0., 0.55))
            .child(card);
        Some(deferred(backdrop).with_priority(20).into_any_element())
    }
}
