//! Окно «Фильтры сообщений» и заглушка на месте скрытого сообщения.

use crate::lang::tr;
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};

use super::{Cielgram, Phase, mac, motion};
use gpui_kit::assets::IconName;
use crate::{
    filters::Filters,
    privacy,
    theme::{self, c},
};

pub(super) struct FilterUi {
    pub list: std::rc::Rc<std::cell::RefCell<Filters>>,
    input: Entity<InputState>,
    pub(super) open: bool,
    /// Новый фильтр — только для открытого чата.
    here: bool,
    error: Option<&'static str>,
}

impl FilterUi {
    pub fn new(window: &mut Window, cx: &mut Context<Cielgram>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Слово или /шаблон/, Enter", "Word or /pattern/, Enter")));
        cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                if this.filters.open {
                    this.add_filter(window, cx);
                }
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
            .rounded(px(crate::extras::bubble_radius()))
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
        // До входа настройки сами окно поверх: там их убираем, чтобы не спорили слоями.
        if !matches!(self.phase, Phase::Ready { .. }) {
            self.settings_open = false;
        }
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

    pub(super) fn filters_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = self.filters.open.then_some(());
        let (_, shown, open) = self.motion.filters.sample("filters", now, theme::BOX, window, cx)?;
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
        let rows: Vec<AnyElement> = rows
            .into_iter()
            .enumerate()
            .map(|(i, (pattern, place))| {
                mac::row()
                    .gap_2()
                    .child(div().flex_1().min_w_0().truncate().child(pattern))
                    .child(div().max_w(px(140.)).truncate().text_xs().text_color(c(theme::SUB)).child(place))
                    .child(mac::icon_button_id(("filter-remove", i), IconName::Close).on_click(cx.listener(move |this, _, _, cx| {
                        this.filters.list.borrow_mut().remove(i);
                        this.refilter(cx);
                    })))
                    .into_any_element()
            })
            .collect();
        let here_on = self.filters.here && self.selected.is_some();
        let scope = |id: &'static str, label: &str, here: bool, cx: &mut Context<Self>| {
            mac::segment(id, label, here == here_on).on_click(cx.listener(move |this, _, _, cx| {
                this.filters.here = here;
                cx.notify();
            }))
        };
        let mut scopes = mac::segments().child(scope("filter-all", tr("Во всех чатах", "In all chats"), false, cx));
        if self.selected.is_some() {
            scopes = scopes.child(scope("filter-here", tr("Только в открытом", "Only in the open one"), true, cx));
        }
        let card = mac::sheet(theme::DIALOG_WIDE)
            .child(mac::sheet_header(
                tr("Фильтры сообщений", "Message filters"),
                mac::close_button("filters-close").on_click(cx.listener(|this, _, _, cx| {
                    this.filters.open = false;
                    cx.notify();
                })),
            ))
            .child(mac::field(&self.filters.input))
            // Один вариант — не выбор.
            .children(self.selected.is_some().then_some(scopes))
            .child(mac::note(tr("Чужие сообщения с этими словами прячутся только на этом компьютере. Шаблон — регулярное выражение между косыми чертами.", "Messages from others with these words are hidden on this computer only. A pattern is a regular expression between slashes.")))
            .children(self.filters.error.map(|e| div().text_sm().text_color(c(theme::RED)).child(e)))
            .child(
                div()
                    .id("filter-list")
                    .max_h(px(260.))
                    .overflow_y_scroll()
                    .children(empty.then(|| mac::note(tr("Фильтров пока нет", "No filters yet"))))
                    .children((!empty).then(|| mac::card(rows))),
            );
        let backdrop = deferred(mac::overlay_at(card, shown)).with_priority(20).into_any_element();
        Some(motion::layer(backdrop, open))
    }
}
