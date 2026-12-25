//! Детали левой колонки по Telegram для macOS: ширина, шапка, поиск, вкладки папок и полосы разделов.

use std::{cell::RefCell, rc::Rc, time::Duration};

use gpui_kit::{
    MouseButton, MouseDownEvent,
    Animation, AnimationExt as _, AnyElement, App, Bounds, Context, Div, Entity, Focusable as _, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Window,
    WindowControlArea, assets::IconName, component::input::{Input, InputState}, div, prelude::FluentBuilder as _, px,
};

use super::{Cielgram, mac, motion};
use crate::model::{Chat, ChatKind};
use crate::msg_search::Kind;
use crate::lang::tr;
use crate::privacy;
use crate::theme::{self, c};

/// Ширина колонки: как в macOS, но в узком окне она не отнимает место у переписки.
pub(super) fn width(window: &Window) -> f32 {
    (f32::from(window.viewport_size().width) * 0.36).clamp(320.0, 458.0).round()
}

/// Полоса над разделом списка: «Глобальный поиск», «Сообщения».
pub(super) fn section(label: &str) -> Div {
    div()
        .h(px(20.))
        .w_full()
        .flex_none()
        .px(px(10.))
        .flex()
        .items_center()
        .bg(c(theme::DIALOG_OVER))
        .text_size(theme::text(theme::T_SECTION))
        .text_color(c(theme::SUB))
        .child(label.to_uppercase())
}

impl Cielgram {
    /// Шапка: кружки окна слева, по центру свой аватар и название, действия справа.
    pub(super) fn column_header(&self, title: SharedString, own: bool, stack: Option<impl IntoElement>, actions: Vec<AnyElement>, cx: &mut Context<Self>) -> Div {
        let avatar = own.then(|| {
            let id = self.myself.unwrap_or_default();
            let picture = self.avatars.get(&id).filter(|_| !privacy::on()).cloned();
            // Имя берём своё: чата с собой в списке может не быть, и тогда в кружке стояла бы буква из заголовка.
            let account = self.accounts.current_name();
            let name = self.me.profile.as_ref().map(|p| p.name()).or(account).unwrap_or_else(|| title.to_string());
            div()
                .id("own-avatar")
                .occlude()
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.settings_open = true;
                    cx.notify();
                }))
                .child(mac::avatar(id, &name, picture, 24.))
        });
        div()
            .h(px(46.))
            .flex_none()
            .relative()
            .window_control_area(WindowControlArea::Drag)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .text_size(theme::text(theme::T_TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .children(stack)
                    .children(avatar)
                    .child(title),
            )
            .child(div().absolute().left(px(11.)).top(px(16.)).child(mac::traffic_lights()))
            .child(div().absolute().right(px(6.)).top(px(6.)).flex().gap_1().children(actions))
    }

    /// Поле поиска. Пока в нём пусто и курсора нет, значок и подсказка стоят по центру
    /// и уезжают влево, когда поиск открывают.
    pub(super) fn search_pill(&self, input: &Entity<InputState>, label: &'static str, room: f32, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let empty = input.read(cx).value().is_empty();
        let open = !empty || input.focus_handle(cx).is_focused(window);
        let name = SharedString::from(format!("search-open-{label}"));
        let t = motion::value(name, f32::from(u8::from(open)), theme::FOLDER, window, cx);
        // Ширину подписи берём на глаз: от неё зависит только центровка.
        let content = 21.0 + label.chars().count() as f32 * 6.6;
        let centre = ((room - content) / 2.0).max(10.0);
        let left = centre + (10.0 - centre) * t;
        let target = input.clone();
        div()
            .h(px(30.))
            .mx(px(10.))
            .flex_none()
            .relative()
            .flex()
            .items_center()
            .pl(px(26.))
            .pr(px(26.))
            .rounded_full()
            .bg(c(theme::SEARCH_BG))
            .border_1()
            .border_color(c(theme::BORDER))
            .text_size(theme::text(theme::T_BODY))
            .child(div().flex_1().min_w_0().child(Input::new(input).appearance(false).bordered(false)))
            .child(
                div()
                    .absolute()
                    .left(px(left))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(mac::icon(IconName::Search, 14., theme::SUB))
                    // Набранный текст встаёт на место подсказки.
                    .children(empty.then(|| div().whitespace_nowrap().text_color(c(theme::SUB)).child(label))),
            )
            .children(open.then(|| {
                div()
                    .id("search-clear")
                    .absolute()
                    .right(px(8.))
                    .top(px(7.))
                    .size(px(14.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(c(theme::SUB))
                    .cursor_pointer()
                    .child(mac::icon(IconName::Close, 10., theme::PANEL))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        target.update(cx, |s, cx| s.set_value("", window, cx));
                        window.blur(cx);
                        this.search_typed(window, cx);
                        cx.notify();
                    }))
            }))
    }

    /// Вкладки папок: черта под выбранной переезжает к новой.
    pub(super) fn folder_tabs(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut names = vec![(tr("Все чаты", "All Chats").to_string(), None)];
        names.extend(self.folders.iter().map(|f| (f.title.clone(), None)));
        for (i, name) in names.iter_mut().enumerate() {
            name.1 = crate::badges::folder(&self.chats, i.checked_sub(1).and_then(|i| self.folders.get(i)), &self.mentions);
        }
        let marks = self.folder_marks.clone();
        self.tab_strip("folders", names, self.folder, 20., marks, |this, i, _, _| this.folder = i, window, cx)
    }

    /// Вкладки открытого поиска: стоят на месте папок.
    pub(super) fn search_tabs(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let names = SEARCH_TABS.iter().map(|(ru, en)| (tr(ru, en).to_string(), None)).collect();
        let marks = self.search_marks.clone();
        let choose = |this: &mut Self, i, window: &mut Window, cx: &mut Context<Self>| {
            this.search_tab = i;
            this.search_all_typed(window, cx);
        };
        self.tab_strip("search-tabs", names, self.search_tab, 14., marks, choose, window, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn tab_strip(
        &self,
        id: &'static str,
        names: Vec<(String, Option<(usize, bool)>)>,
        selected: usize,
        gap: f32,
        marks: Rc<RefCell<Vec<Bounds<Pixels>>>>,
        choose: fn(&mut Self, usize, &mut Window, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let count = names.len();
        // Места вкладок известны только после раскладки, поэтому берём их из прошлого кадра.
        let line = {
            let marks = marks.borrow();
            marks.get(selected).filter(|_| marks.len() == count).map(|tab| (f32::from(tab.left() - marks[0].left()) + 12.0, f32::from(tab.size.width)))
        };
        let line = line.map(|(x, w)| {
            let x = motion::value(SharedString::from(format!("{id}-line-x")), x, theme::FOLDER, window, cx);
            let w = motion::value(SharedString::from(format!("{id}-line-w")), w, theme::FOLDER, window, cx);
            div().absolute().bottom_0().left(px(x)).w(px(w)).h(px(2.)).bg(c(theme::FG))
        });
        let tabs = names.into_iter().enumerate().map(|(i, (name, badge))| {
            let active = selected == i;
            div()
                .id((id, i))
                .flex_none()
                .h_full()
                .flex()
                .items_center()
                .gap(px(5.))
                .cursor_pointer()
                .text_color(if active { c(theme::FG) } else { c(theme::SUB) })
                .hover(|s| s.text_color(c(theme::FG)))
                // Правый щелчок по папке открывает её меню.
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    if id == "folders" && this.folder_has_menu(i) {
                        this.folder_menu = Some((i, ev.position));
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    choose(this, i, window, cx);
                    cx.notify();
                }))
                .child(name)
                .children(badge.map(|(n, quiet)| counter(n.to_string(), quiet)))
        });
        div()
            .id(id)
            .flex_none()
            .h(px(38.))
            .px(px(12.))
            .overflow_x_scroll()
            .border_b_1()
            .border_color(c(theme::SEPARATOR))
            .text_size(theme::text(theme::T_BODY))
            .child(
                // Свой ряд: так замер вкладок не зависит от прокрутки и отступов.
                div()
                    .h_full()
                    .flex_none()
                    .flex()
                    .gap(px(gap))
                    .on_children_prepainted(move |bounds: Vec<Bounds<Pixels>>, window: &mut Window, _: &mut App| {
                        let mut marks = marks.borrow_mut();
                        let moved = marks.len() != bounds.len()
                            || marks.iter().zip(&bounds).any(|(a, b)| a.size.width != b.size.width || a.left() - marks[0].left() != b.left() - bounds[0].left());
                        if moved {
                            *marks = bounds;
                            window.request_animation_frame();
                        }
                    })
                    .children(tabs),
            )
            .when_some(line, |d, line| d.child(line))
    }

    /// Ряд недавних в пустом поиске: «Избранное» и люди из верха списка чатов.
    pub(super) fn recent_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hide = privacy::on();
        let saved = self.myself.map(|id| (id, tr("Избранное", "Saved").to_string()));
        let people: Vec<(i64, String)> = saved
            .into_iter()
            .chain(
                self.chats
                    .iter()
                    .filter(|ch| !ch.archived && matches!(ch.kind, ChatKind::Contact | ChatKind::NonContact) && Some(ch.id) != self.myself)
                    .take(12)
                    .map(|ch| (ch.id, privacy::chat(hide, ch).name)),
            )
            .collect();
        if people.is_empty() {
            return None;
        }
        let cells = people.into_iter().map(|(id, name)| {
            let picture = self.avatars.get(&id).filter(|_| !hide).cloned();
            div()
                .id(("recent", id as usize))
                .flex_none()
                .w(px(66.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| this.open_row(id, window, cx)))
                .child(mac::avatar(id, &name, picture, 45.))
                .child(div().w(px(60.)).truncate().text_center().text_size(theme::text(theme::T_TIME)).text_color(c(theme::SUB)).child(name))
        });
        Some(div().id("recents").h(px(RECENTS)).flex_none().w_full().px(px(4.)).pt(px(8.)).flex().overflow_x_scroll().children(cells).into_any_element())
    }
}

/// Высота ряда недавних.
pub(super) const RECENTS: f32 = 80.0;

/// Вкладки поиска: подписи по-русски и по-английски.
pub(super) const SEARCH_TABS: [(&str, &str); 7] =
    [("Чаты", "Chats"), ("Каналы", "Channels"), ("Боты", "Apps"), ("Фото", "Photos"), ("Видео", "Videos"), ("Ссылки", "Links"), ("Музыка", "Music")];

/// Что вкладка ищет среди сообщений; `None` — сообщения на ней не нужны.
pub(super) fn kind(tab: usize) -> Option<Kind> {
    match tab {
        0 => Some(Kind::Messages),
        3 => Some(Kind::Photos),
        4 => Some(Kind::Videos),
        5 => Some(Kind::Links),
        6 => Some(Kind::Music),
        _ => None,
    }
}

/// Оставляет чаты, которые показывает вкладка: на вкладках вложений их нет.
pub(super) fn narrow(tab: usize, listed: &mut Vec<&Chat>, found: &mut Vec<Chat>) {
    let fits = |ch: &Chat| match tab {
        0 => true,
        1 => ch.kind == ChatKind::Channel,
        2 => ch.kind == ChatKind::Bot,
        _ => false,
    };
    listed.retain(|ch| fits(ch));
    found.retain(fits);
}

/// «Печатает» вместо последнего сообщения: три точки, по которым слева направо бежит волна.
pub(super) fn typing(chat: i64) -> Div {
    let dots = div().flex().gap(px(2.)).with_animation(("typing", chat as usize), Animation::new(Duration::from_millis(900)).repeat(), |row, t| {
        row.children((0..3).map(move |i| {
            let wave = (std::f32::consts::TAU * (t - i as f32 * 0.15)).sin().max(0.0);
            div().size(px(4.)).rounded_full().bg(c(theme::SUB)).opacity(0.4 + 0.6 * wave)
        }))
    });
    div().flex().items_center().gap(px(4.)).child(dots).child(tr("печатает", "typing"))
}

/// Значок непрочитанного: кружок 20, в заглушённых — серый.
pub(super) fn counter(text: String, quiet: bool) -> Div {
    let (bg, ink): (u32, Hsla) = if quiet { (theme::BADGE_MUTED, c(theme::FG)) } else { (theme::ACCENT, c(theme::OUT_FG)) };
    div()
        .flex_none()
        .h(px(20.))
        .min_w(px(20.))
        .px(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(c(bg))
        .text_color(ink)
        .text_size(theme::text(theme::T_TIME))
        .child(text)
}
