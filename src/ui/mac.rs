//! Детали оформления «как в macOS»: кнопки окна, капсулы, круглые кнопки, аватары.

use gpui_kit::{
    assets::IconName,
    component::{
        Icon, IconNamed as _,
        input::{Input, InputState},
    },
    prelude::FluentBuilder as _,
    *,
};

use super::{Cielgram, motion};
use crate::theme::{self, c};

/// Значок из набора Lucide.
pub(super) fn icon(name: IconName, size: f32, color: u32) -> Icon {
    let drawing = match crate::icons::variant(crate::extras::icons()) {
        Some((prefix, _)) => Icon::default().path(format!("{prefix}{}", name.path())),
        None => Icon::new(name),
    };
    drawing.size(px(size)).text_color(c(color))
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
    icon_button_id(id, name)
}

pub(super) fn icon_button_id(id: impl Into<ElementId>, name: IconName) -> Stateful<Div> {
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

/// Пара цветов по номеру: кружок без фото и имя автора в группе.
pub(super) fn colors(id: i64) -> (u32, u32) {
    const COLORS: [(u32, u32); 7] = [
        (0xff885e, 0xff516a),
        (0xffcd6a, 0xffa85c),
        (0x82b1ff, 0x665fff),
        (0xa0de7e, 0x54cb68),
        (0x53edd6, 0x28c9b7),
        (0x72d5fd, 0x2a9ef1),
        (0xe0a2f3, 0xd669ed),
    ];
    COLORS[id.unsigned_abs() as usize % COLORS.len()]
}

/// Что написать в кружке без фото: первая буква или цифра имени, иначе значок-эмодзи.
/// `None`: в имени только знаки, которые по одному не читаются (вышел бы пунктирный кружок).
fn initial(name: &str) -> Option<String> {
    let pictograph = |c: &char| matches!(u32::from(*c), 0x2600..=0x27bf | 0x1f000..=0x1faff);
    let ch = name.chars().find(|c| c.is_alphanumeric()).or_else(|| name.chars().find(pictograph))?;
    Some(ch.to_uppercase().to_string())
}

#[cfg(test)]
mod initial_tests {
    #[::core::prelude::v1::test]
    fn a_circle_without_a_photo_shows_something_readable() {
        assert_eq!(super::initial("i'm").as_deref(), Some("I"));
        assert_eq!(super::initial("  «Анна»").as_deref(), Some("А"));
        assert_eq!(super::initial("🔥").as_deref(), Some("🔥"));
        // Одиночный комбинируемый знак и пустое имя.
        assert_eq!(super::initial("\u{323}"), None);
        assert_eq!(super::initial(""), None);
    }
}

/// Кружок чата: фото или первая буква на цветном фоне (цвет постоянный для чата).
pub(super) fn avatar(id: i64, name: &str, picture: Option<std::path::PathBuf>, size: f32) -> Div {
    let (top, bottom) = colors(id);
    let initial = initial(name);
    let radius = crate::extras::avatar_shape().radius(size);
    // У «Ответов» вместо фото стрелка.
    let replies = id == crate::replies::CHAT;
    let picture = picture.filter(|_| !replies);
    div()
        .size(px(size))
        .flex_none()
        .rounded(px(radius))
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .map(|d| match picture {
            Some(path) => d.child(img(crate::photo::file(path)).size(px(size)).rounded(px(radius)).object_fit(ObjectFit::Cover)),
            None => d
                .bg(linear_gradient(180., linear_color_stop(c(top), 0.), linear_color_stop(c(bottom), 1.)))
                .text_size(px(size * 0.4))
                .text_color(c(0xffffff))
                .map(|d| match initial {
                    _ if replies => d.child(icon(IconName::Reply, size * 0.55, 0xffffff)),
                    Some(letter) => d.child(letter),
                    None => d.child(icon(IconName::User, size * 0.55, 0xffffff)),
                }),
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
            .rounded_full()
            .bg(Hsla { a: 0.94, ..c(0x262626) })
            .border_1()
            .border_color(c(0x383838))
            .occlude()
            .child(div().relative().size_full().flex()
            // Пилюля под выбранным пунктом переезжает.
            .child(motion::SlidingPill { index: if self.settings_open { 2 } else if self.contacts_open { 0 } else { 1 }, count: 3 })
            .child(item("tab-contacts", IconName::ContactRound, !self.settings_open && self.contacts_open)
                .on_click(cx.listener(|this, _, _, cx| this.open_contacts(cx))))
            .child(item("tab-chats", IconName::MessagesSquare, !self.settings_open && !self.contacts_open).on_click(cx.listener(
                |this, _, _, cx| {
                    this.contacts_open = false;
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
            ))))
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
pub(super) fn switch(on: bool) -> Switch {
    Switch { on }
}

/// Ручка переезжает, дорожка перекрашивается. Строке с переключателем нужен свой `id`.
#[derive(IntoElement)]
pub(super) struct Switch {
    on: bool,
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let on = self.on;
        let v = motion::value("switch", f32::from(u8::from(on)), theme::SHORT, window, cx);
        let track = match theme::out_dark() {
            true => 0x8e8e93,
            false => theme::out_bg(),
        };
        div()
            .relative()
            .w(px(40.))
            .h(px(22.))
            .flex_none()
            .rounded_full()
            .bg(c(0x3a3a3c))
            .child(div().absolute().top_0().left_0().size_full().rounded_full().bg(c(track)).opacity(v))
            // Светлый акцент: белая ручка на нём не видна, берём тёмную.
            .child(
                div()
                    .absolute()
                    .top(px(2.))
                    .left(px(2. + 14. * v))
                    .w(px(22.))
                    .h(px(18.))
                    .rounded_full()
                    .bg(c(if on && !theme::out_dark() { theme::OUT_FG } else { 0xffffff })),
            )
    }
}

/// Окно поверх затемнения. `priority` — кто кого перекрывает.
/// Появляется само; у каждого места вызова своё появление.
#[allow(dead_code)] // окна, которым плавный уход не нужен
#[track_caller]
pub(super) fn overlay(card: impl IntoElement) -> Div {
    let id = ElementId::CodeLocation(*std::panic::Location::caller());
    let dim = motion::enter(shade(), ElementId::NamedChild(id.clone().into(), "dim".into()), theme::BOX, |el, t| el.opacity(t));
    let card = motion::enter(fitted(card), id, theme::BOX, rise);
    overlay_base().child(dim).child(card)
}

/// Окно, чьё проявление `shown` (0..1) ведёт вызывающий: так оно может и уходить плавно.
#[track_caller]
pub(super) fn overlay_at(card: impl IntoElement, shown: f32) -> Div {
    overlay_base().child(shade().opacity(shown)).child(rise(fitted(card), shown))
}

/// Окно не выше окна программы: в низком его содержимое прокручивается.
#[track_caller]
fn fitted(card: impl IntoElement) -> Div {
    let id = ElementId::CodeLocation(*std::panic::Location::caller());
    let inner = div().id(ElementId::NamedChild(id.into(), "fit".into())).min_h_0().overflow_y_scroll().child(card);
    div().relative().max_h_full().flex().flex_col().child(inner)
}

fn overlay_base() -> Div {
    div().absolute().top_0().left_0().size_full().occlude().flex().items_center().justify_center()
}

fn shade() -> Div {
    div().absolute().top_0().left_0().size_full().bg(hsla(0., 0., 0., 0.55))
}

fn rise(card: Div, t: f32) -> Div {
    card.opacity(t).top(px((1.0 - t) * 14.0))
}

/// Листок диалога: тёмный, с тонкой обводкой; внутри карточки и капсулы.
pub(super) fn sheet(width: f32) -> Div {
    div()
        .w(px(width))
        .p_4()
        .flex()
        .flex_col()
        .gap_3()
        .rounded(px(theme::R_PANEL))
        .bg(c(theme::BACKDROP))
        .border_1()
        .border_color(c(theme::BORDER))
}

/// Заголовок по центру, кнопка закрытия слева.
pub(super) fn sheet_header(title: &str, close: impl IntoElement) -> Div {
    div()
        .h(px(34.))
        .relative()
        .flex()
        .items_center()
        .child(div().absolute().inset_0().flex().items_center().justify_center().font_weight(FontWeight::SEMIBOLD).child(title.to_string()))
        .child(close)
}

/// Поле ввода капсулой.
pub(super) fn field(input: &Entity<InputState>) -> Div {
    capsule().px_3().py_1().child(Input::new(input).appearance(false).bordered(false))
}

/// Главная кнопка окна во всю ширину.
pub(super) fn primary(id: &'static str, text: &str) -> Stateful<Div> {
    let (bg, ink) = theme::on_colors();
    div()
        .id(id)
        .h(px(40.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(c(bg))
        .text_color(c(ink))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .hover(|s| s.opacity(0.85))
        .child(text.to_string())
}

/// Текстовая ссылка под главной кнопкой.
pub(super) fn link(id: &'static str, text: &str) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .justify_center()
        .text_sm()
        .text_color(c(0x7ab3ff))
        .cursor_pointer()
        .hover(|s| s.opacity(0.8))
        .child(text.to_string())
}

/// Дорожка для переключателя вариантов.
pub(super) fn segments() -> Div {
    div().flex().gap_1().p(px(3.)).rounded_full().bg(c(theme::PANEL))
}

pub(super) fn segment(id: &'static str, text: &str, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_1()
        .py_1()
        .flex()
        .justify_center()
        .rounded_full()
        .text_sm()
        .cursor_pointer()
        .relative()
        .child(motion::Highlight { on, color: theme::DIALOG_ACTIVE })
        .child(div().relative().child(text.to_string()))
}

/// Значок программы на экранах входа.
pub(super) fn logo() -> Div {
    static PICTURE: std::sync::LazyLock<std::sync::Arc<Image>> =
        std::sync::LazyLock::new(|| std::sync::Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("../../assets/icon.png").to_vec())));
    div().size(px(88.)).flex_none().child(img(PICTURE.clone()).size_full())
}
