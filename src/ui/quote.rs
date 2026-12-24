//! Ответ с цитатой: человек выделяет часть сообщения в отдельном поле.

use std::ops::Range;

use gpui_kit::component::input::{Textarea, TextareaState};

use super::*;
use crate::model::Quote;

/// Telegram принимает цитаты не длиннее этого.
const LIMIT: usize = 1024;

/// Выделенное `chosen` из поля `shown` как цитата из `original`.
/// Поле можно было и поправить, поэтому берём только то, что есть в самом сообщении.
fn cut(original: &str, spans: &[Span], shown: &str, chosen: Range<usize>) -> Option<Quote> {
    let text = shown.get(chosen.clone())?.trim();
    if text.is_empty() || text.chars().count() > LIMIT {
        return None;
    }
    let skipped = shown.get(chosen.clone()).map_or(0, |s| s.len() - s.trim_start().len());
    let hint = chosen.start + skipped;
    // Повторяющийся кусок берём там, где его выделили.
    let at = original.get(hint..).filter(|rest| rest.starts_with(text)).map(|_| hint).or_else(|| original.find(text))?;
    let end = at + text.len();
    let spans = spans
        .iter()
        .filter(|s| matches!(s.kind, SpanKind::Bold | SpanKind::Italic | SpanKind::Underline | SpanKind::Strike | SpanKind::Spoiler))
        .filter_map(|s| {
            let range = s.range.start.max(at)..s.range.end.min(end);
            (range.start < range.end).then(|| Span { range: range.start - at..range.end - at, kind: s.kind.clone() })
        })
        .collect();
    Some(Quote { text: text.to_string(), offset: original[..at].encode_utf16().count() as i32, spans })
}

pub(super) struct Picking {
    message: i32,
    original: String,
    spans: Vec<Span>,
    field: Entity<TextareaState>,
}

impl Cielgram {
    fn replied(&self) -> Option<Msg> {
        let id = self.reply?;
        self.shown.borrow().iter().find(|m| m.id == id && !m.text.is_empty()).cloned()
    }

    fn open_quote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.replied() else { return };
        let field = cx.new(|cx| TextareaState::new(window, cx).rows(4));
        field.update(cx, |s, cx| {
            s.set_value(m.text.clone(), window, cx);
            s.focus(window, cx);
        });
        self.picking = Some(Picking { message: m.id, original: m.text, spans: m.spans, field });
        cx.notify();
    }

    fn take_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picking) = &self.picking else { return };
        let state = picking.field.read(cx);
        let Some(quote) = cut(&picking.original, &picking.spans, &state.value(), state.selected_range()) else {
            self.error = Some(tr("Выделите в тексте сообщения, что процитировать", "Select the part of the message to quote").to_string());
            cx.notify();
            return;
        };
        self.quote = Some((picking.message, quote));
        self.picking = None;
        self.error = None;
        self.compose.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// Цитата к этому ответу, если она выбрана.
    pub(super) fn take_quote(&mut self, reply_to: Option<i32>) -> Option<Quote> {
        self.picking = None;
        self.quote.take().filter(|(id, _)| Some(*id) == reply_to).map(|(_, q)| q)
    }

    /// Текст выбранной цитаты для строки над полем ввода.
    pub(super) fn quoted_part(&self) -> Option<&str> {
        self.quote.as_ref().filter(|(id, _)| Some(*id) == self.reply).map(|(_, q)| q.text.as_str())
    }

    /// Ссылка «Цитировать часть» рядом с «Отмена».
    pub(super) fn quote_link(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        (!privacy::on() && self.replied().is_some()).then(|| {
            mac::link("quote-part", tr("Цитировать часть", "Quote a part"))
                .on_click(cx.listener(|this, _, window, cx| this.open_quote(window, cx)))
                .into_any_element()
        })
    }

    pub(super) fn quote_panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        let picking = self.picking.as_ref().filter(|p| Some(p.message) == self.reply)?;
        Some(
            div()
                .mx_3()
                .py_1()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_sm().text_color(c(theme::SUB)).child(tr("Выделите часть сообщения", "Select a part of the message")))
                .child(Textarea::new(&picking.field))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_3()
                        .child(mac::link("quote-take", tr("Цитировать выделенное", "Quote the selection")).on_click(cx.listener(|this, _, window, cx| this.take_selection(window, cx))))
                        .child(mac::link("quote-close", tr("Закрыть", "Close")).on_click(cx.listener(|this, _, _, cx| {
                            this.picking = None;
                            cx.notify();
                        }))),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Span, SpanKind, cut};

    #[test]
    fn the_quote_is_taken_where_it_was_selected() {
        let text = "раз два раз";
        let second = text.rfind("раз").unwrap();
        let q = cut(text, &[Span { range: 0..text.len(), kind: SpanKind::Bold }], text, second..text.len()).unwrap();
        assert_eq!((q.text.as_str(), q.offset), ("раз", 8));
        assert_eq!(q.spans[0].range, 0..q.text.len());
    }

    #[test]
    fn spaces_are_trimmed_and_foreign_text_is_refused() {
        assert_eq!(cut("abc def", &[], "abc def", 3..7).unwrap().offset, 4);
        assert!(cut("abc", &[], "abc xyz", 4..7).is_none());
        assert!(cut("abc", &[], "abc", 1..1).is_none());
    }
}
