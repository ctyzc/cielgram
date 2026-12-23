//! Разметка в поле ввода: `**жирный**`, `__курсив__`, `++подчёркнутый++`, `~~зачёркнутый~~`,
//! `` `код` ``, `||спойлер||`, `>>цитата<<`, `[текст](адрес)`. В поле и в черновиках лежит простой
//! текст с этими метками; в оформление Telegram они превращаются при отправке.

use std::ops::Range;

use crate::model::{Span, SpanKind};

/// Невидимый разделитель: им отбивают метку внутри слова. Рядом с меткой при разборе выбрасывается.
const JOIN: char = '\u{2060}';

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Style {
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
    Spoiler,
    Quote,
}

impl Style {
    pub const ALL: [Style; 7] =
        [Style::Bold, Style::Italic, Style::Underline, Style::Strike, Style::Code, Style::Spoiler, Style::Quote];

    pub fn marks(self) -> (&'static str, &'static str) {
        match self {
            Style::Bold => ("**", "**"),
            Style::Italic => ("__", "__"),
            Style::Underline => ("++", "++"),
            Style::Strike => ("~~", "~~"),
            Style::Code => ("`", "`"),
            Style::Spoiler => ("||", "||"),
            Style::Quote => (">>", "<<"),
        }
    }

    fn kind(self) -> SpanKind {
        match self {
            Style::Bold => SpanKind::Bold,
            Style::Italic => SpanKind::Italic,
            Style::Underline => SpanKind::Underline,
            Style::Strike => SpanKind::Strike,
            Style::Code => SpanKind::Code,
            Style::Spoiler => SpanKind::Spoiler,
            Style::Quote => SpanKind::Quote,
        }
    }

    /// Эти метки встречаются в обычном тексте (`__init__`, `C++`, `a||b`): внутри слова не считаются.
    fn whole_words(self) -> bool {
        matches!(self, Style::Italic | Style::Underline | Style::Spoiler)
    }
}

fn boundary(c: Option<char>) -> bool {
    c.is_none_or(|c| !c.is_alphanumeric())
}

fn solid(c: Option<char>) -> bool {
    c.is_some_and(|c| !c.is_whitespace())
}

/// Длина веб-адреса в начале строки: внутри него метки не ищем.
fn url_len(s: &str) -> usize {
    if !["http://", "https://", "www.", "tg://"].iter().any(|p| s.starts_with(p)) {
        return 0;
    }
    let end = s.find(|c: char| c.is_whitespace()).unwrap_or(s.len());
    s[..end].trim_end_matches(['*', '_', '~', '|', '+', '<', '`', JOIN]).len()
}

/// `[текст](адрес)` с начала строки: длина всей записи, текст и адрес.
fn link_at(s: &str) -> Option<(usize, &str, &str)> {
    let rest = s.strip_prefix('[')?;
    // Конец подписи — скобка, парная открывающей: иначе «[тест] и [ссылка](…)» стало бы одной ссылкой.
    let mut depth = 0;
    let (mid, _) = rest.char_indices().find(|&(_, c)| {
        match c {
            '[' => depth += 1,
            ']' if depth == 0 => return true,
            ']' => depth -= 1,
            _ => {}
        }
        false
    })?;
    if !rest[mid..].starts_with("](") {
        return None;
    }
    let label = &rest[..mid];
    let tail = &rest[mid + 2..];
    let close = tail.find(')')?;
    let url = &tail[..close];
    let known = ["http://", "https://", "tg://"].iter().any(|p| url.starts_with(p));
    if label.is_empty() || label.contains('\n') || url.contains(char::is_whitespace) || !known {
        return None;
    }
    Some((1 + mid + 2 + close + 1, label, url))
}

/// Где в `s` (после открывающей метки) стоит закрывающая.
fn closing(s: &str, style: Style) -> Option<usize> {
    let close = style.marks().1;
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        let url = url_len(rest);
        if url > 0 {
            i += url;
            continue;
        }
        if rest.starts_with(close) && i > 0 {
            let before = s[..i].chars().next_back();
            let after = rest[close.len()..].chars().next();
            if solid(before) && (!style.whole_words() || boundary(after)) {
                return Some(i);
            }
        }
        // Метки внутри кода не в счёт.
        if style != Style::Code && rest.starts_with('`') {
            if let Some(j) = rest[1..].find('`') {
                i += j + 2;
                continue;
            }
        }
        i += rest.chars().next().map_or(1, char::len_utf8);
    }
    None
}

fn walk(s: &str, mut prev: Option<char>, out: &mut String, spans: &mut Vec<Span>) {
    let mut i = 0;
    let span = |spans: &mut Vec<Span>, from: usize, to: usize, kind: SpanKind| {
        if from < to {
            spans.push(Span { range: from..to, kind });
        }
    };
    'next: while i < s.len() {
        let rest = &s[i..];
        let url = if boundary(prev) { url_len(rest) } else { 0 };
        if url > 0 {
            out.push_str(&rest[..url]);
            prev = rest[..url].chars().next_back();
            i += url;
            continue;
        }
        // ```блок```
        if let Some(body) = rest.strip_prefix("```") {
            if let Some(j) = body.find("```").filter(|j| *j > 0) {
                let from = out.len();
                out.push_str(body[..j].trim_matches('\n'));
                span(spans, from, out.len(), SpanKind::Code);
                i += j + 6;
                prev = Some('`');
                continue;
            }
        }
        if let Some((len, label, url)) = link_at(rest) {
            let from = out.len();
            walk(label, None, out, spans);
            let kind = match url.strip_prefix("tg://user?id=").filter(|id| id.parse::<i64>().is_ok()) {
                Some(id) => SpanKind::Mention(id.to_string()),
                None => SpanKind::Link(url.to_string()),
            };
            span(spans, from, out.len(), kind);
            i += len;
            prev = Some(')');
            continue;
        }
        for style in Style::ALL {
            let (open, close) = style.marks();
            let Some(body) = rest.strip_prefix(open) else { continue };
            if !solid(body.chars().next()) || (style.whole_words() && !boundary(prev)) {
                continue;
            }
            let Some(j) = closing(body, style) else { continue };
            if out.ends_with(JOIN) {
                out.pop();
            }
            let from = out.len();
            if style == Style::Code {
                out.push_str(&body[..j]);
            } else {
                walk(&body[..j], None, out, spans);
            }
            span(spans, from, out.len(), style.kind());
            i += open.len() + j + close.len();
            prev = close.chars().next_back();
            if s[i..].starts_with(JOIN) {
                i += JOIN.len_utf8();
            }
            continue 'next;
        }
        // Метка без пары остаётся текстом целиком, чтобы `**` не распалось на две `*`.
        let c = rest.chars().next().unwrap_or(' ');
        out.push(c);
        prev = Some(c);
        i += c.len_utf8();
    }
}

/// Набранное → текст без меток и участки оформления (байты в новом тексте).
pub fn parse(source: &str) -> (String, Vec<Span>) {
    let (mut out, mut spans) = (String::new(), Vec::new());
    walk(source, None, &mut out, &mut spans);
    spans.sort_by_key(|s| (s.range.start, std::cmp::Reverse(s.range.end)));
    // Telegram срезает пробелы по краям сообщения: участки сдвигаем вместе с текстом.
    let cut = out.len() - out.trim_start().len();
    let text = out.trim().to_string();
    for s in &mut spans {
        s.range = s.range.start.saturating_sub(cut).min(text.len())..s.range.end.saturating_sub(cut).min(text.len());
    }
    spans.retain(|s| !s.range.is_empty());
    (text, spans)
}

/// Метки участка, если его оформление набирается с клавиатуры.
fn marks_of(text: &str, span: &Span) -> Option<(String, String)> {
    let shown = &text[span.range.clone()];
    let style = Style::ALL.into_iter().find(|s| s.kind() == span.kind);
    match &span.kind {
        _ if style.is_some() => style.map(|s| (s.marks().0.to_string(), s.marks().1.to_string())),
        SpanKind::Link(url) if url != shown => Some(("[".into(), format!("]({url})"))),
        SpanKind::Mention(id) if id.parse::<i64>().is_ok() => Some(("[".into(), format!("](tg://user?id={id})"))),
        _ => None,
    }
}

/// Обратно: сообщение с оформлением → то, что надо набрать, чтобы получить его снова.
pub fn unparse(text: &str, spans: &[Span]) -> String {
    let mut list: Vec<(Range<usize>, String, String, bool)> = spans
        .iter()
        .filter(|s| s.fits(text))
        .filter_map(|s| {
            let part = &text[s.range.clone()];
            let from = s.range.start + (part.len() - part.trim_start().len());
            let to = s.range.end - (part.len() - part.trim_end().len());
            let span = Span { range: from..to.max(from), kind: s.kind.clone() };
            let words = Style::ALL.into_iter().any(|st| st.whole_words() && st.kind() == s.kind);
            marks_of(text, &span).filter(|_| from < to).map(|(a, b)| (span.range, a, b, words))
        })
        .collect();
    list.sort_by_key(|(r, ..)| (r.start, std::cmp::Reverse(r.end)));
    // Пересекающиеся участки метками не записать: режем по границе внешнего.
    let mut i = 0;
    while i < list.len() {
        let cross = list[..i].iter().map(|(r, ..)| r.end).filter(|end| *end > list[i].0.start && *end < list[i].0.end).min();
        if let Some(end) = cross {
            let mut tail = list[i].clone();
            tail.0.start = end;
            list[i].0.end = end;
            let at = list.partition_point(|(r, ..)| (r.start, std::cmp::Reverse(r.end)) <= (tail.0.start, std::cmp::Reverse(tail.0.end)));
            list.insert(at, tail);
        }
        i += 1;
    }
    let mut cuts: Vec<usize> = list.iter().flat_map(|(r, ..)| [r.start, r.end]).collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut out = String::new();
    let mut done = 0;
    for at in cuts {
        out.push_str(&text[done..at]);
        done = at;
        // Сначала закрываем (внутренние раньше внешних), потом открываем (внешние раньше).
        for (_, _, close, words) in list.iter().rev().filter(|(r, ..)| r.end == at) {
            out.push_str(close);
            if *words && !boundary(text[at..].chars().next()) {
                out.push(JOIN);
            }
        }
        for (_, open, _, words) in list.iter().filter(|(r, ..)| r.start == at) {
            if *words && !boundary(text[..at].chars().next_back()) {
                out.push(JOIN);
            }
            out.push_str(open);
        }
    }
    out.push_str(&text[done..]);
    out
}

/// Ставит или снимает оформление выделенного. Отдаёт новый текст и новое выделение;
/// `None`, если выделять нечего.
pub fn toggle(value: &str, selection: Range<usize>, style: Style) -> Option<(String, Range<usize>)> {
    let picked = value.get(selection.clone())?;
    let from = selection.start + (picked.len() - picked.trim_start().len());
    let to = selection.end - (picked.len() - picked.trim_end().len());
    if from >= to {
        return None;
    }
    let (open, close) = style.marks();
    let (head, body, tail) = (&value[..from], &value[from..to], &value[to..]);
    // Метки снаружи выделения — снимаем.
    if let (Some(h), Some(t)) = (head.strip_suffix(open), tail.strip_prefix(close)) {
        let h = h.strip_suffix(JOIN).unwrap_or(h);
        let t = t.strip_prefix(JOIN).unwrap_or(t);
        return Some((format!("{h}{body}{t}"), h.len()..h.len() + body.len()));
    }
    // Метки захвачены выделением — тоже снимаем.
    if let Some(inner) = body.strip_prefix(open).and_then(|b| b.strip_suffix(close)) {
        return Some((format!("{head}{inner}{tail}"), from..from + inner.len()));
    }
    let glue = |needed: bool| if needed && style.whole_words() { "\u{2060}" } else { "" };
    let a = glue(!boundary(head.chars().next_back()));
    let b = glue(!boundary(tail.chars().next()));
    let start = from + a.len() + open.len();
    Some((format!("{head}{a}{open}{body}{close}{b}{tail}"), start..start + body.len()))
}

/// Выделенное → ссылка на `url`. Адрес без схемы считается веб-адресом.
pub fn link(value: &str, selection: Range<usize>, url: &str) -> Option<(String, Range<usize>)> {
    let url = url.trim().replace(' ', "%20").replace('(', "%28").replace(')', "%29");
    let body = value.get(selection.clone()).filter(|b| !b.trim().is_empty() && !b.contains(['[', ']', '\n']))?;
    if url.is_empty() {
        return None;
    }
    let url = if url.contains("://") { url } else { format!("https://{url}") };
    let made = format!("[{body}]({url})");
    let end = selection.start + made.len();
    Some((format!("{}{made}{}", &value[..selection.start], &value[selection.end..]), end..end))
}

/// Закрытое спойлером — шашечками: для строк списка, цитат и закреплённого.
pub fn mask(text: &str, spans: &[Span]) -> String {
    let hidden = |at: usize| spans.iter().any(|s| s.kind == SpanKind::Spoiler && s.range.contains(&at));
    text.char_indices().map(|(i, c)| if hidden(i) && !c.is_whitespace() { '▒' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn got(source: &str) -> (String, Vec<(Range<usize>, SpanKind)>) {
        let (text, spans) = parse(source);
        (text, spans.into_iter().map(|s| (s.range, s.kind)).collect())
    }

    #[test]
    fn brackets_before_a_link_stay_text() {
        let (text, spans) = parse("[тест] и [ссылка](https://example.com)");
        assert_eq!(text, "[тест] и ссылка");
        assert_eq!(spans.len(), 1);
        assert_eq!(&text[spans[0].range.clone()], "ссылка");
        assert_eq!(parse("[a [b] c](https://example.com)").0, "a [b] c");
    }

    #[test]
    fn every_marker() {
        for style in Style::ALL {
            let (a, b) = style.marks();
            assert_eq!(got(&format!("x {a}да{b} y")), ("x да y".into(), vec![(2..6, style.kind())]), "{style:?}");
        }
    }

    #[test]
    fn links_mentions_and_nesting() {
        assert_eq!(got("[сайт](https://a.ru/x_y)"), ("сайт".into(), vec![(0..8, SpanKind::Link("https://a.ru/x_y".into()))]));
        assert_eq!(got("[Вася](tg://user?id=42)"), ("Вася".into(), vec![(0..8, SpanKind::Mention("42".into()))]));
        assert_eq!(got("**a __b__ c**"), ("a b c".into(), vec![(0..5, SpanKind::Bold), (2..3, SpanKind::Italic)]));
        assert_eq!(got("**https://a.ru**").0, "https://a.ru");
    }

    #[test]
    fn ordinary_text_stays() {
        for s in ["2 * 3 ** 4", "a || b || c", "C++ и C++", "i++ + j++", "my__var__name", "f(**a, **b)", "https://a.ru/__init__/x", "`**не код", "[1](не адрес)", "~~", "****", "> цитата"] {
            assert_eq!(got(s), (s.to_string(), Vec::new()), "{s}");
        }
        assert_eq!(got("`**x**`"), ("**x**".into(), vec![(0..5, SpanKind::Code)]), "внутри кода метки — текст");
    }

    #[test]
    fn editing_keeps_the_formatting() {
        for source in [
            "обычный текст",
            "**жирный** и __курсив__, ++черта++ ~~мимо~~ `код` ||тайна|| >>слова<<",
            "[сайт](https://a.ru) и [Вася](tg://user?id=7)",
            "**a __b__ c** d",
        ] {
            let (text, spans) = parse(source);
            assert_eq!(parse(&unparse(&text, &spans)), (text, spans), "{source}");
        }
        // Внутри слова и внахлёст: так бывает в сообщениях из других клиентов.
        let text = "приветмир";
        for spans in [
            vec![Span { range: 6..12, kind: SpanKind::Italic }],
            vec![Span { range: 0..12, kind: SpanKind::Bold }, Span { range: 6..18, kind: SpanKind::Spoiler }],
        ] {
            let (back, again) = parse(&unparse(text, &spans));
            assert_eq!(back, text);
            for at in 0..text.len() {
                let kinds = |list: &[Span]| Style::ALL.map(|s| list.iter().any(|x| x.kind == s.kind() && x.range.contains(&at)));
                assert_eq!(kinds(&again), kinds(&spans), "байт {at}");
            }
        }
    }

    #[test]
    fn toggling_the_selection() {
        let (v, sel) = toggle("один два три", 8..15, Style::Bold).unwrap();
        assert_eq!(v, "один **два** три");
        assert_eq!(&v[sel.clone()], "два");
        assert_eq!(toggle(&v, sel, Style::Bold).unwrap().0, "один два три");
        assert_eq!(toggle("**a**", 0..5, Style::Bold).unwrap().0, "a");
        assert_eq!(toggle("abc", 1..1, Style::Bold), None);
        // Часть слова курсивом: метка отбита невидимым знаком и всё равно читается.
        let (v, sel) = toggle("привет", 2..6, Style::Italic).unwrap();
        assert_eq!(parse(&v), ("привет".into(), vec![Span { range: 2..6, kind: SpanKind::Italic }]));
        assert_eq!(toggle(&v, sel, Style::Italic).unwrap().0, "привет");
    }

    #[test]
    fn links_and_spoiler_mask() {
        assert_eq!(link("тут сайт", 7..15, "a.ru").unwrap().0, "тут [сайт](https://a.ru)");
        assert_eq!(link("x", 0..1, "  "), None);
        let (text, spans) = parse("код ||12 34||!");
        assert_eq!(mask(&text, &spans), "код ▒▒ ▒▒!");
    }
}
