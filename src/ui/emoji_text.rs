//! Кастомные эмодзи внутри текста сообщения: на их месте в строке оставляется пробел
//! шириной с букву, а картинка рисуется поверх, когда раскладка текста уже известна.
//! Пока картинки нет или она не разобралась, в тексте стоит обычный эмодзи.

use std::{collections::HashMap, ops::Range, path::PathBuf};

use gpui_kit::*;

use crate::{
    model::{Msg, SpanKind},
    sticker,
};

/// Сторона кадра: эмодзи на экране — около двадцати точек.
const SIDE: u32 = 64;
/// Идеографический пробел: ширина в один кегль.
const GAP: &str = "\u{3000}";

pub(super) struct Emoji {
    /// Скачанные файлы по номеру эмодзи.
    pub files: HashMap<i64, PathBuf>,
    pub players: sticker::Stickers,
}

impl Default for Emoji {
    fn default() -> Self {
        Self { files: HashMap::new(), players: sticker::Stickers::with_side(SIDE) }
    }
}

impl Emoji {
    pub fn picture(&self, id: i64) -> Option<ImageSource> {
        let path = self.files.get(&id)?;
        if path.extension().is_some_and(|e| e == "webp") {
            self.players.still(path).then(|| crate::photo::file(path.clone()))
        } else {
            self.players.show(path).map(ImageSource::from)
        }
    }

    /// Сообщение, в котором готовые эмодзи заменены пробелами, и картинки с их местами.
    /// `None`: заменять нечего.
    pub fn prepare(&self, m: &Msg) -> Option<(Msg, Vec<(usize, ImageSource)>)> {
        let ready = m
            .spans
            .iter()
            .filter_map(|s| match s.kind {
                SpanKind::CustomEmoji(id) => Some((s.range.clone(), self.picture(id)?)),
                _ => None,
            })
            .collect();
        substitute(m, ready)
    }
}

/// Меняет участки `ready` на пробелы и пересчитывает границы остального оформления.
fn substitute<T>(m: &Msg, mut ready: Vec<(Range<usize>, T)>) -> Option<(Msg, Vec<(usize, T)>)> {
    ready.sort_by_key(|(r, _)| r.start);
    let mut text = String::new();
    let mut places = Vec::new();
    let mut cut = Vec::new();
    let mut done = 0;
    for (range, picture) in ready {
        // Участки от сервера могут оказаться какими угодно: пересекающиеся и кривые пропускаем.
        if range.start < done || range.is_empty() {
            continue;
        }
        let (Some(before), Some(_)) = (m.text.get(done..range.start), m.text.get(range.clone())) else { continue };
        text.push_str(before);
        places.push((text.len(), picture));
        cut.push((range.clone(), text.len()));
        text.push_str(GAP);
        done = range.end;
    }
    if places.is_empty() {
        return None;
    }
    text.push_str(m.text.get(done..)?);
    // Где в новом тексте оказался байт `at` старого.
    let moved = |at: usize| {
        let Some((range, new)) = cut.iter().rev().find(|(r, _)| r.start <= at) else { return at };
        if at < range.end {
            if at == range.start { *new } else { new + GAP.len() }
        } else {
            new + GAP.len() + (at - range.end)
        }
    };
    let mut out = m.clone();
    for span in &mut out.spans {
        span.range = moved(span.range.start)..moved(span.range.end);
    }
    out.text = text;
    Some((out, places))
}

/// Текст и картинки поверх него.
pub(super) struct Inline {
    pub body: AnyElement,
    pub layout: TextLayout,
    pub places: Vec<(usize, ImageSource)>,
}

impl Element for Inline {
    type RequestLayoutState = ();
    type PrepaintState = Vec<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.body.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        self.body.prepaint(window, cx);
        let line = self.layout.line_height();
        let (side, gap) = (line * 0.85, window.text_style().font_size.to_pixels(window.rem_size()));
        self.places
            .iter()
            .filter_map(|(at, picture)| {
                // Конец пробела всегда на той же строке, что и он сам, а начало — не всегда.
                let end = self.layout.position_for_index(at + GAP.len())?;
                let origin = point(end.x - (gap + side) / 2., end.y + (line - side) / 2.);
                let mut image = img(picture.clone()).size(side).object_fit(ObjectFit::Contain).into_any_element();
                image.layout_as_root(size(side.into(), side.into()), window, cx);
                image.prepaint_at(origin, window, cx);
                Some(image)
            })
            .collect()
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        images: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.body.paint(window, cx);
        for image in images {
            image.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    // Не `*`: вместе с ним пришёл бы макрос `test` из gpui.
    use super::{GAP, substitute};
    use crate::model::{Msg, Span, SpanKind};

    #[test]
    fn emoji_become_gaps_and_spans_follow() {
        let text = "a 🔵 жир 🙂 end";
        let at = |w: &str| text.find(w).map(|a| a..a + w.len()).unwrap();
        let m: Msg = serde_json::from_value(serde_json::json!({
            "id": 1, "chat_id": 1, "outgoing": false, "sender": "", "text": text, "date": 0,
            "reply_to": null, "edited": false, "spans": [], "reactions": [], "service": null,
        }))
        .unwrap();
        let mut m = m;
        m.spans = vec![
            Span { range: at("жир 🙂 end"), kind: SpanKind::Bold },
            Span { range: at("end"), kind: SpanKind::Italic },
        ];
        // Второй участок лежит внутри первого, третий режет букву: оба пропускаются.
        let ready = vec![(at("🙂"), 2), (at("🔵"), 1), (3..5, 3), (at("ж").start + 1..at("жир").end, 4)];
        let (out, places) = substitute(&m, ready).unwrap();
        assert_eq!(out.text, format!("a {GAP} жир {GAP} end"));
        assert_eq!(places.iter().map(|p| p.1).collect::<Vec<_>>(), [1, 2]);
        assert!(places.iter().all(|p| out.text[p.0..].starts_with(GAP)));
        assert_eq!(&out.text[out.spans[0].range.clone()], format!("жир {GAP} end"));
        assert_eq!(&out.text[out.spans[1].range.clone()], "end");
        assert!(substitute::<()>(&m, Vec::new()).is_none());
    }
}
