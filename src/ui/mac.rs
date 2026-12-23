//! Детали оформления «как в macOS»: кнопки окна, капсулы, круглые кнопки, аватары.

use gpui_kit::{assets::IconName, component::Icon, prelude::FluentBuilder as _, *};

use super::Cielgram;
use crate::theme::{self, c};

/// Значок из набора Lucide.
pub(super) fn icon(name: IconName, size: f32, color: u32) -> Icon {
    Icon::new(name).size(px(size)).text_color(c(color))
}

/// Три кружка вместо шапки окна: закрыть, свернуть, развернуть.
/// Нажатия обрабатывает сама Windows по областям окна, поэтому обработчиков тут нет.
pub(super) fn traffic_lights() -> Div {
    let light = |id: &'static str, color: u32, area: WindowControlArea| {
        div()
            .id(id)
            .size(px(13.))
            .rounded_full()
            .bg(c(color))
            .hover(|s| s.opacity(0.75))
            .occlude()
            .window_control_area(area)
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .child(light("win-close", 0xff5f57, WindowControlArea::Close))
        .child(light("win-min", 0xfebc2e, WindowControlArea::Min))
        .child(light("win-max", 0x28c840, WindowControlArea::Max))
}

/// Капсула шапки и поля ввода: тёмная, с тонкой обводкой.
pub(super) fn capsule() -> Div {
    div().rounded(px(24.)).bg(c(theme::COMPOSE)).border_1().border_color(c(theme::BORDER))
}

/// Значок-кнопка без фона, для капсул и шапки боковой панели.
pub(super) fn icon_button(id: &'static str, name: IconName) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(34.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        // Иначе область перетаскивания окна забирает щелчок себе.
        .occlude()
        .hover(|s| s.bg(c(theme::DIALOG_OVER)))
        .child(icon(name, 19., theme::FG))
}

/// Отдельная круглая кнопка у поля ввода. `lit` — подсвечена (есть что отправить).
pub(super) fn round_button(id: &'static str, name: IconName, lit: bool) -> Stateful<Div> {
    let (bg, ink) = if lit { (theme::out_bg(), theme::out_fg()) } else { (theme::COMPOSE, theme::FG) };
    div()
        .id(id)
        .size(px(44.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(c(bg))
        .border_1()
        .border_color(c(theme::BORDER))
        .cursor_pointer()
        .hover(|s| s.opacity(0.85))
        .child(icon(name, 20., ink))
}

/// Кружок чата: фото или первая буква на цветном фоне (цвет постоянный для чата).
pub(super) fn avatar(id: i64, name: &str, picture: Option<std::path::PathBuf>, size: f32) -> Div {
    const COLORS: [(u32, u32); 7] = [
        (0xff885e, 0xff516a),
        (0xffcd6a, 0xffa85c),
        (0x82b1ff, 0x665fff),
        (0xa0de7e, 0x54cb68),
        (0x53edd6, 0x28c9b7),
        (0x72d5fd, 0x2a9ef1),
        (0xe0a2f3, 0xd669ed),
    ];
    let (top, bottom) = COLORS[id.unsigned_abs() as usize % COLORS.len()];
    let initial = name.chars().next().map(|ch| ch.to_uppercase().to_string()).unwrap_or_default();
    div()
        .size(px(size))
        .flex_none()
        .rounded_full()
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .map(|d| match picture {
            Some(path) => d.child(img(path).size(px(size)).rounded_full().object_fit(ObjectFit::Cover)),
            None => d
                .bg(linear_gradient(180., linear_color_stop(c(top), 0.), linear_color_stop(c(bottom), 1.)))
                .text_size(px(size * 0.4))
                .text_color(c(0xffffff))
                .child(initial),
        })
}

impl Cielgram {
    /// Плавающая панель внизу списка: чаты и настройки.
    pub(super) fn bottom_bar(&self, cx: &mut Context<Self>) -> Div {
        let item = |id: &'static str, name: IconName, on: bool| {
            div()
                .id(id)
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .when(on, |d| d.bg(hsla(0., 0., 1., 0.10)))
                .hover(|s| s.bg(hsla(0., 0., 1., 0.07)))
                .child(icon(name, 22., if on { theme::FG } else { theme::SUB }))
        };
        div()
            .absolute()
            .bottom(px(10.))
            .left(px(18.))
            .right(px(18.))
            .h(px(52.))
            .p(px(4.))
            .flex()
            .gap_1()
            .rounded_full()
            .bg(Hsla { a: 0.94, ..c(0x262626) })
            .border_1()
            .border_color(c(0x383838))
            .occlude()
            .child(item("tab-chats", IconName::MessagesSquare, !self.settings_open).on_click(cx.listener(
                |this, _, _, cx| {
                    this.settings_open = false;
                    this.folder = 0;
                    cx.notify();
                },
            )))
            .child(item("open-settings", IconName::Settings, self.settings_open).on_click(cx.listener(
                |this, _, _, cx| {
                    this.settings_open = true;
                    cx.notify();
                },
            )))
    }
}

/// Шапка страницы справа: кнопка назад и заголовок по центру.
pub(super) fn page_header(title: &str, back: impl IntoElement) -> Div {
    div()
        .h(px(56.))
        .flex_none()
        .px_3()
        .relative()
        .flex()
        .items_center()
        .window_control_area(WindowControlArea::Drag)
        .child(div().absolute().inset_0().flex().items_center().justify_center().font_weight(FontWeight::SEMIBOLD).child(title.to_string()))
        .child(back)
}

/// Прокручиваемое тело страницы: столбик карточек по центру.
pub(super) fn page(id: &'static str, content: Vec<AnyElement>) -> Stateful<Div> {
    div()
        .id(id)
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .items_center()
        .child(div().w_full().max_w(px(600.)).flex_none().px_4().pb_6().flex().flex_col().gap_2().children(content))
}

/// Карточка-группа: строки разделены тонкими линиями.
pub(super) fn card(rows: Vec<AnyElement>) -> Div {
    let mut card = div().flex_none().flex().flex_col().rounded(px(theme::R_BOX)).bg(c(theme::PANEL)).overflow_hidden();
    for (i, row) in rows.into_iter().enumerate() {
        if i > 0 {
            card = card.child(div().h(px(1.)).mx_3().bg(c(theme::BORDER)));
        }
        card = card.child(row);
    }
    card
}

/// Строка карточки: подпись слева, управление справа.
pub(super) fn row() -> Div {
    div().px_3().py_2().min_h(px(44.)).flex().items_center().justify_between().gap_4().hover(|s| s.bg(c(theme::DIALOG_OVER)))
}

pub(super) fn label(text: &str, hint: &str) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .child(div().child(text.to_string()))
        .children((!hint.is_empty()).then(|| div().text_xs().text_color(c(theme::SUB)).child(hint.to_string())))
}

pub(super) fn section_title(text: &str) -> Div {
    div().flex_none().px_3().pt_2().text_xs().text_color(c(theme::SUB)).child(text.to_uppercase())
}

pub(super) fn note(text: &str) -> Div {
    div().flex_none().px_3().text_xs().text_color(c(theme::SUB)).child(text.to_string())
}

/// Переключатель, как в macOS.
pub(super) fn switch(on: bool) -> Div {
    let track = match (on, theme::out_dark()) {
        (false, _) => 0x3a3a3c,
        (true, true) => 0x8e8e93,
        (true, false) => theme::out_bg(),
    };
    div()
        .w(px(40.))
        .h(px(22.))
        .p(px(2.))
        .flex_none()
        .flex()
        .rounded_full()
        .bg(c(track))
        .when(on, |d| d.justify_end())
        // Светлый акцент: белая ручка на нём не видна, берём тёмную.
        .child(div().w(px(22.)).h(px(18.)).rounded_full().bg(c(if on && !theme::out_dark() { theme::OUT_FG } else { 0xffffff })))
}
