//! Общие медиа в профиле: вкладки, сетка фото и видео, списки файлов, ссылок, музыки и голосовых.

use gpui_kit::{assets::IconName, prelude::FluentBuilder as _, *};

use super::{Cielgram, mac};
use crate::{
    audio,
    lang::tr,
    model::{Cmd, MediaKind, Msg, fmt_date, fmt_duration, fmt_size},
    privacy,
    shared::{Request, Tab},
    theme::{self, c},
};

/// Плиток в ряду.
const COLUMNS: usize = 7;
/// Скругление внешних углов сетки.
const CORNER: f32 = 14.;
/// Размер, под который ужимается миниатюра.
const TILE: f32 = 200.;

fn tab_name(tab: Tab) -> &'static str {
    match tab {
        Tab::Media => tr("Медиа", "Media"),
        Tab::Files => tr("Файлы", "Files"),
        Tab::Links => tr("Ссылки", "Links"),
        Tab::Music => tr("Музыка", "Music"),
        Tab::Voice => tr("Голосовые", "Voice"),
    }
}

/// Месяц и год даты по местному времени.
fn month_of(unix: i64) -> (u32, i32) {
    let date = fmt_date(unix);
    let mut parts = date.split('.').skip(1).map(|p| p.parse().unwrap_or(0));
    let month = parts.next().unwrap_or(1);
    (month as u32, parts.next().unwrap_or(1970))
}

/// Заголовок месяца; год пишется только у прошлых.
fn month_title((month, year): (u32, i32), now: i32) -> String {
    let names = [
        tr("Январь", "January"), tr("Февраль", "February"), tr("Март", "March"), tr("Апрель", "April"),
        tr("Май", "May"), tr("Июнь", "June"), tr("Июль", "July"), tr("Август", "August"),
        tr("Сентябрь", "September"), tr("Октябрь", "October"), tr("Ноябрь", "November"), tr("Декабрь", "December"),
    ];
    let name = names[(month.clamp(1, 12) - 1) as usize];
    if year == now { name.to_string() } else { format!("{name} {year}") }
}

/// Идущие подряд сообщения одного месяца: список уже упорядочен по времени.
fn by_month(items: &[Msg]) -> impl Iterator<Item = ((u32, i32), &[Msg])> {
    items.chunk_by(|a, b| month_of(a.date) == month_of(b.date)).map(|part| (month_of(part[0].date), part))
}

/// Скругления по углам: левый верхний, правый верхний, левый нижний, правый нижний.
fn round([top_left, top_right, bottom_left, bottom_right]: [Pixels; 4]) -> CornersRefinement<AbsoluteLength> {
    CornersRefinement {
        top_left: Some(top_left.into()),
        top_right: Some(top_right.into()),
        bottom_left: Some(bottom_left.into()),
        bottom_right: Some(bottom_right.into()),
    }
}

/// Цвет значка файла по расширению.
fn file_color(extension: &str) -> u32 {
    match extension {
        "rar" | "zip" | "7z" | "gz" | "tar" => 0xc99a2e,
        _ => 0x3d7fd6,
    }
}

/// Расширение из имени файла, не длиннее того, что влезает в значок.
fn extension(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).filter(|e| (1..=4).contains(&e.chars().count())).unwrap_or_default()
}

/// Адреса из сообщения; открываются только веб-страницы.
fn links(m: &Msg) -> Vec<String> {
    let spans = m.spans.iter().filter_map(|s| match &s.kind {
        crate::model::SpanKind::Link(u) => Some(u.clone()),
        _ => None,
    });
    let mut out: Vec<String> = Vec::new();
    for url in spans.chain(m.link.iter().map(|l| l.url.clone())) {
        // Адрес без схемы («example.com») Telegram тоже считает ссылкой.
        let url = if url.contains("://") { url } else if url.contains(':') { continue } else { format!("https://{url}") };
        if (url.starts_with("http://") || url.starts_with("https://")) && !out.contains(&url) {
            out.push(url);
        }
    }
    out
}

impl Cielgram {
    /// Сообщения открытой вкладки без скрытых фильтрами, от новых к старым.
    pub(super) fn shared_items(&self) -> Vec<Msg> {
        let filters = self.filters.list.borrow();
        let items = self.shared.list().map(|l| l.items.as_slice()).unwrap_or_default();
        items.iter().filter(|m| !filters.hides(m.chat_id, m.id, m.outgoing, &m.text)).cloned().collect()
    }

    pub(super) fn shared_more(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.shared.current() else { return };
        let chat = self.shared.chat;
        if let Some(before) = self.shared.lists[tab.index()].next() {
            let _ = self.tg.cmds.send(Cmd::Shared(Request::Page { chat, tab, before }));
            cx.notify();
        }
    }

    /// Открывает переписку на этом сообщении.
    pub(super) fn show_in_chat(&mut self, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        let chat = self.shared.chat;
        let topic = self.shared.list().and_then(|l| l.items.iter().find(|m| m.id == id)).map(|m| m.topic);
        self.shared_menu = None;
        self.info_open = false;
        if self.is_forum(chat) {
            self.jump_to_topic(chat, topic.unwrap_or(0), id, window, cx);
        } else {
            self.jump_to(id, cx);
        }
    }

    /// Всё про общие медиа для страницы профиля.
    pub(super) fn shared_section(&mut self, chat: i64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.shared.open(chat) {
            // CIEL_DEMO_SHARED=номер: сразу нужная вкладка демо-режима.
            if let Some(tab) = std::env::var("CIEL_DEMO_SHARED").ok().and_then(|v| v.parse::<usize>().ok()).and_then(|i| Tab::ALL.get(i)) {
                self.shared.tab = *tab;
            }
            let _ = self.tg.cmds.send(Cmd::Shared(Request::Counts { chat }));
        }
        let mut out = Vec::new();
        match &self.shared.counts {
            None => return out,
            Some(Err(e)) => {
                out.push(mac::note(&tf!("Не удалось загрузить медиа: {e}", "Could not load media: {e}")).into_any_element());
                return out;
            }
            Some(Ok(_)) => {}
        }
        let Some(tab) = self.shared.current() else { return out };
        // Первая страница вкладки.
        if self.shared.list().is_some_and(|l| l.items.is_empty()) {
            self.shared_more(cx);
        }
        let mut bar = mac::segments();
        for t in self.shared.tabs() {
            let id: &'static str = match t {
                Tab::Media => "shared-media",
                Tab::Files => "shared-files",
                Tab::Links => "shared-links",
                Tab::Music => "shared-music",
                Tab::Voice => "shared-voice",
            };
            bar = bar.child(mac::segment(id, tab_name(t), t == tab).on_click(cx.listener(move |this, _, _, cx| {
                this.shared.tab = t;
                this.shared_menu = None;
                cx.notify();
            })));
        }
        out.push(div().flex_none().pt_2().child(bar).into_any_element());

        let items = self.shared_items();
        let now = month_of(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)).1;
        match tab {
            // Снимки и файлы разложены по месяцам.
            Tab::Media | Tab::Files => {
                for (month, part) in by_month(&items) {
                    out.push(mac::section_title(&month_title(month, now)).into_any_element());
                    if tab == Tab::Media {
                        out.push(self.shared_grid(part, cx));
                    } else {
                        out.push(self.file_card(part, cx));
                    }
                }
            }
            _ => {
                let rows: Vec<AnyElement> = items.iter().map(|m| self.shared_row(tab, m, cx)).collect();
                if !rows.is_empty() {
                    out.push(mac::card(rows).into_any_element());
                }
            }
        }
        let list = &self.shared.lists[tab.index()];
        if let Some(e) = list.error.clone() {
            out.push(mac::note(&tf!("Не загрузилось: {e}", "Could not load: {e}")).into_any_element());
            out.push(mac::link("shared-retry", tr("Повторить", "Retry")).on_click(cx.listener(move |this, _, _, cx| {
                this.shared.lists[tab.index()].error = None;
                this.shared_more(cx);
            }))
            .into_any_element());
        } else if list.loading.is_some() {
            out.push(mac::note(tr("Загрузка…", "Loading…")).into_any_element());
        } else if !list.end {
            // Метка в конце списка: показалась у нижнего края — пора грузить дальше.
            let weak = cx.entity().downgrade();
            let sentinel = canvas(
                move |bounds, window, _| {
                    if bounds.top() < window.viewport_size().height + px(400.) {
                        let weak = weak.clone();
                        window.on_next_frame(move |_, cx| {
                            weak.update(cx, |this, cx| this.shared_more(cx)).ok();
                        });
                    }
                },
                |_, _, _, _| {},
            );
            out.push(sentinel.flex_none().w_full().h(px(1.)).into_any_element());
        }
        out
    }

    fn shared_grid(&self, items: &[Msg], cx: &mut Context<Self>) -> AnyElement {
        let st = self.media.borrow();
        let last = items.len().div_ceil(COLUMNS).saturating_sub(1);
        let rows = items.chunks(COLUMNS).enumerate().map(|(line, row)| {
            let tiles = row.iter().enumerate().map(|(column, m)| {
                // Картинку рамка не обрезает по скруглению: углы задаются самой плитке.
                let corners = [line == 0 && column == 0, line == 0 && column == COLUMNS - 1, line == last && column == 0, line == last && column == COLUMNS - 1]
                    .map(|on| px(if on { CORNER } else { 0. }));
                let key = (m.chat_id, m.id);
                let (chat, id) = key;
                let video = m.media.as_ref().filter(|i| i.kind == MediaKind::Video);
                let mut note = video.map(|i| fmt_duration(i.duration));
                if let Some(p) = st.progress.get(&key) {
                    note = Some(tf!("{p}% · отменить", "{p}% · cancel"));
                } else if st.busy.contains(&key) {
                    note = Some(tr("загрузка…", "loading…").into());
                }
                let picture = st.previews.get(&key).map(|p| {
                    let mut picture = img(crate::photo::source(p.clone(), TILE, TILE)).size_full().object_fit(ObjectFit::Cover);
                    picture.style().corner_radii = round(corners);
                    picture
                });
                let places = st.places.clone();
                let mut tile = div();
                tile.style().corner_radii = round(corners);
                tile
                    .id(("shared-tile", id as usize))
                    .relative()
                    .flex_1()
                    .aspect_square()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(hsla(0., 0., 0.5, 0.15))
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.85))
                    .on_click(cx.listener(move |this, _, window, cx| this.shared_click(chat, id, window, cx)))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        this.shared_menu = Some((id, ev.position));
                        cx.notify();
                    }))
                    .map(|d| match picture {
                        Some(picture) => d.child(picture),
                        None => d.child(mac::icon(if video.is_some() { IconName::Film } else { IconName::Image }, 24., theme::SUB)),
                    })
                    // Отсюда просмотр фото разворачивает снимок.
                    .child(canvas(move |bounds, _, _| {
                        places.borrow_mut().insert(key, bounds);
                    }, |_, _, _, _| {}).absolute().top_0().left_0().size_full())
                    .children(note.map(|n| {
                        div().absolute().left(px(5.)).top(px(5.)).px_2().rounded_full().bg(hsla(0., 0., 0.0, 0.6)).text_xs().text_color(hsla(0., 0., 1.0, 0.95)).child(n)
                    }))
                    .into_any_element()
            });
            let mut tiles: Vec<AnyElement> = tiles.collect();
            tiles.resize_with(COLUMNS, || div().flex_1().into_any_element());
            div().flex().children(tiles)
        });
        div().flex_none().flex().flex_col().children(rows).into_any_element()
    }

    /// Файлы одного месяца: черта между строками идёт от текста, а не от края.
    fn file_card(&self, items: &[Msg], cx: &mut Context<Self>) -> AnyElement {
        let mut card = div().flex_none().flex().flex_col().rounded(px(theme::R_CARD)).bg(c(theme::PANEL)).overflow_hidden();
        for (i, m) in items.iter().enumerate() {
            if i > 0 {
                card = card.child(mac::separator().ml(px(theme::ROW_INSET + 52.)));
            }
            card = card.child(self.shared_row(Tab::Files, m, cx));
        }
        card.into_any_element()
    }

    fn shared_click(&mut self, chat: i64, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        self.media_click(chat, id, window, cx);
        cx.notify();
    }

    fn shared_row(&self, tab: Tab, m: &Msg, cx: &mut Context<Self>) -> AnyElement {
        let mut m = m.clone();
        privacy::message(privacy::on(), &mut m);
        let key = (m.chat_id, m.id);
        let (chat, id) = key;
        let st = self.media.borrow();
        let info = m.media.clone();
        let menu = cx.listener(move |this: &mut Self, ev: &MouseDownEvent, _, cx| {
            this.shared_menu = Some((id, ev.position));
            cx.notify();
        });
        let date = fmt_date(m.date);
        let state = if let Some(p) = st.progress.get(&key) {
            Some(tf!("{p}% · отменить", "{p}% · cancel"))
        } else if st.busy.contains(&key) {
            Some(tr("загрузка…", "loading…").to_string())
        } else {
            None
        };
        let holder = div().id(("shared-row", id as usize)).on_mouse_down(MouseButton::Right, menu);
        match tab {
            Tab::Music | Tab::Voice => {
                let Some(info) = info else { return holder.into_any_element() };
                let title = match tab {
                    Tab::Voice if m.sender.is_empty() => tr("Голосовое сообщение", "Voice message").to_string(),
                    Tab::Voice => m.sender.clone(),
                    _ if info.label.is_empty() => tr("Аудио", "Audio").to_string(),
                    _ => info.label.clone(),
                };
                let playback = st.playback.filter(|p| p.key == key);
                let note = state.unwrap_or_else(|| match playback {
                    Some(p) => format!("{} / {}", fmt_duration(p.pos.as_secs() as i32), fmt_duration(p.total.as_secs_f32().round() as i32)),
                    None => format!("{} · {date}", fmt_duration(info.duration)),
                });
                let weak = cx.entity().downgrade();
                let speed = matches!(tab, Tab::Voice).then(|| super::speed_button(weak.clone()));
                let click = {
                    let weak = weak.clone();
                    move |_: &MouseDownEvent, window: &mut Window, cx: &mut App| {
                        weak.update(cx, |this, cx| this.shared_click(chat, id, window, cx)).ok();
                    }
                };
                let voice = matches!(tab, Tab::Voice);
                let colors = audio::Colors { ink: theme::FG, paper: theme::PANEL };
                let what = audio::Card { id, title: Some(title), note, wave: voice.then(|| info.waveform.clone()), unplayed: false, colors };
                let card = audio::card(what, playback, click, move |part, _, cx| {
                    weak.update(cx, |this, cx| {
                        this.audio.seek(key, part);
                        this.sync_audio(cx);
                    })
                    .ok();
                }, speed);
                holder.px_3().py_1().child(card).into_any_element()
            }
            Tab::Links => {
                let urls = links(&m);
                let card = m.link.as_ref();
                let title = card
                    .map(|l| if l.title.is_empty() { l.site.clone() } else { l.title.clone() })
                    .filter(|t| !t.is_empty())
                    .or_else(|| urls.first().map(|u| u.split('/').nth(2).unwrap_or(u).to_string()))
                    .unwrap_or_else(|| tr("Ссылка", "Link").into());
                let first = urls.first().cloned();
                let about = card.map(|l| l.description.clone()).filter(|d| !d.is_empty());
                let letter = title.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_default();
                let picture = card.filter(|l| l.photo).and_then(|_| st.previews.get(&key));
                let square = div().size(px(36.)).flex_none().flex().items_center().justify_center().rounded(px(8.));
                let square = match picture {
                    Some(p) => square.child(img(crate::photo::source(p.clone(), 36., 36.)).size_full().rounded(px(8.)).object_fit(ObjectFit::Cover)),
                    None => square.bg(c(theme::DIALOG_ACTIVE)).font_weight(FontWeight::SEMIBOLD).child(letter),
                };
                holder
                    .px(px(theme::ROW_INSET))
                    .py_2()
                    .flex()
                    .gap_3()
                    .cursor_pointer()
                    .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                    .on_click(move |_, _, cx| {
                        if let Some(u) = &first {
                            crate::desktop::open_url(cx, u);
                        }
                    })
                    .child(square)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_size(theme::text(theme::T_NAME)).font_weight(FontWeight::SEMIBOLD).child(title))
                            .children(about.map(|d| div().truncate().text_size(theme::text(12.)).text_color(c(theme::DIALOG_TEXT)).child(d)))
                            .children(urls.iter().take(3).map(|u| div().truncate().text_size(theme::text(12.)).text_color(c(0x7ab3ff)).child(u.clone())))
                            .child(div().text_size(theme::text(theme::T_TIME)).text_color(c(theme::SUB)).child(date)),
                    )
                    .into_any_element()
            }
            _ => {
                let title = info.as_ref().map(|i| i.label.clone()).filter(|l| !l.is_empty()).unwrap_or_else(|| tr("Файл", "File").into());
                let mut sub = vec![state.unwrap_or_else(|| if st.done.contains_key(&key) { "✓".into() } else { "↓".into() })];
                if let Some(size) = info.as_ref().map(|i| i.size).filter(|s| *s > 0) {
                    sub[0] = format!("{} {}", sub[0], fmt_size(size));
                }
                sub.push(date);
                let kind = extension(&title);
                holder
                    .px(px(theme::ROW_INSET))
                    .h(px(64.))
                    .flex()
                    .items_center()
                    .gap_3()
                    .cursor_pointer()
                    .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                    .on_click(cx.listener(move |this, _, window, cx| this.shared_click(chat, id, window, cx)))
                    .child(
                        div()
                            .size(px(40.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .map(|d| match st.previews.get(&key) {
                                Some(p) => d.child(img(crate::photo::source(p.clone(), 40., 40.)).size_full().rounded(px(6.)).object_fit(ObjectFit::Cover)),
                                None if kind.is_empty() => d.bg(c(file_color(&kind))).child(mac::icon(IconName::File, 19., 0xffffff)),
                                None => d.bg(c(file_color(&kind))).text_size(theme::text(theme::T_TIME)).font_weight(FontWeight::SEMIBOLD).text_color(c(0xffffff)).child(kind.clone()),
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_size(theme::text(theme::T_NAME)).child(title))
                            .child(div().text_size(theme::text(theme::T_TIME)).text_color(c(theme::SUB)).child(sub.join(" • "))),
                    )
                    .into_any_element()
            }
        }
    }

}

#[cfg(test)]
mod tests {
    use super::{extension, links};

    #[test]
    fn file_badge_takes_a_short_extension() {
        assert_eq!(extension("отчёт.final.PDF"), "pdf");
        assert_eq!(extension("README"), "");
        assert_eq!(extension("a.torrent"), "");
    }

    #[test]
    fn only_web_links_are_opened() {
        let mut m: crate::model::Msg = serde_json::from_str(
            r#"{"id":1,"chat_id":1,"outgoing":false,"sender":"","text":"","date":0,"reply_to":null,"edited":false,"spans":[],"reactions":[],"service":null}"#,
        )
        .unwrap();
        for u in ["example.com/a", "https://x.y", "file:///c:/x", "tg://join?invite=1", "https://x.y"] {
            m.spans.push(crate::model::Span { range: 0..0, kind: crate::model::SpanKind::Link(u.into()) });
        }
        assert_eq!(links(&m), ["https://example.com/a", "https://x.y"]);
    }
}
