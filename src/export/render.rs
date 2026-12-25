//! HTML для чтения и JSON для программ. Всё чужое экранируется: текст сообщения не может стать кодом.

use std::{collections::BTreeSet, fmt::Write as _, io, path::Path};

use super::{Attachment, Options, Record, Skip};
use crate::{
    lang::tr,
    model::{MediaKind, Msg, Span, SpanKind, fmt_date_with, fmt_size, fmt_time_with},
};

const PAGE: usize = 1000;

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Ссылка, которую можно поставить в `href`: только обычные схемы. Остальное остаётся текстом.
pub fn safe_href(url: &str) -> Option<String> {
    let url: String = url.chars().filter(|c| !c.is_control() && !c.is_whitespace()).collect();
    let head = url.split(['/', '?', '#']).next().unwrap_or("");
    match head.split_once(':') {
        Some((scheme, _)) => matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https" | "mailto" | "tel" | "tg").then_some(url),
        None => (head.contains('.') && !url.starts_with(['/', '.'])).then(|| format!("https://{url}")),
    }
}

fn link_of(kind: &SpanKind) -> Option<String> {
    match kind {
        SpanKind::Link(url) => safe_href(url),
        SpanKind::Mention(user) if !user.is_empty() && !user.chars().all(|c| c.is_ascii_digit()) => {
            user.chars().all(|c| c.is_ascii_alphanumeric() || c == '_').then(|| format!("https://t.me/{user}"))
        }
        _ => None,
    }
}

fn tag_of(kind: &SpanKind) -> Option<&'static str> {
    Some(match kind {
        SpanKind::Bold => "b",
        SpanKind::Italic => "i",
        SpanKind::Underline => "u",
        SpanKind::Strike => "s",
        SpanKind::Code => "code",
        _ => return None,
    })
}

/// Текст с оформлением. Участки могут пересекаться, поэтому теги открываются и закрываются по кускам.
pub fn rich(text: &str, spans: &[Span]) -> String {
    let spans: Vec<&Span> = spans.iter().filter(|s| s.fits(text)).collect();
    let mut cuts: BTreeSet<usize> = [0, text.len()].into();
    for s in &spans {
        cuts.insert(s.range.start);
        cuts.insert(s.range.end);
    }
    let cuts: Vec<usize> = cuts.into_iter().collect();
    let mut out = String::new();
    for pair in cuts.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        let on: Vec<_> = spans.iter().filter(|s| s.range.start <= from && s.range.end >= to).collect();
        let link = on.iter().find_map(|s| link_of(&s.kind));
        let tags: Vec<_> = on.iter().filter_map(|s| tag_of(&s.kind)).collect();
        if let Some(href) = &link {
            let _ = write!(out, "<a href=\"{}\" rel=\"noopener noreferrer\">", escape(href));
        }
        for t in &tags {
            let _ = write!(out, "<{t}>");
        }
        out.push_str(&escape(&text[from..to]));
        for t in tags.iter().rev() {
            let _ = write!(out, "</{t}>");
        }
        if link.is_some() {
            out.push_str("</a>");
        }
    }
    out
}

fn percent(rel: &str) -> String {
    let mut out = String::new();
    for b in rel.bytes() {
        if b.is_ascii_alphanumeric() || b"/._-".contains(&b) {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

pub fn skip_text(skip: Skip) -> &'static str {
    match skip {
        Skip::Protected => tr("сохранять запрещено", "saving is not allowed"),
        Skip::Expiring => tr("исчезающее, не сохраняется", "disappearing, not saved"),
        Skip::TooBig => tr("больше выбранного размера", "larger than the size limit"),
        Skip::NotSelected => tr("не выбрано для экспорта", "not selected for export"),
        Skip::Unsupported => tr("этот вид вложений не выгружается", "this attachment type is not exported"),
        Skip::Failed => tr("не удалось скачать", "could not be downloaded"),
    }
}

fn kind_text(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Photo => tr("Фото", "Photo"),
        MediaKind::Video => tr("Видео", "Video"),
        MediaKind::Voice => tr("Голосовое", "Voice message"),
        MediaKind::Audio => tr("Аудио", "Audio"),
        MediaKind::Sticker => tr("Стикер", "Sticker"),
        MediaKind::File => tr("Файл", "File"),
        MediaKind::Call => tr("Звонок", "Call"),
        MediaKind::Other => tr("Вложение", "Attachment"),
    }
}

fn attachment_html(r: &Record) -> String {
    let Some(info) = &r.msg.media else {
        return match r.attachment {
            Attachment::Skipped(s) => format!("<div class=skip>{}</div>", skip_text(s)),
            _ => String::new(),
        };
    };
    let name = if info.label.is_empty() { kind_text(info.kind).to_string() } else { info.label.clone() };
    match &r.attachment {
        Attachment::Saved { rel, size } => {
            let src = percent(rel);
            match info.kind {
                MediaKind::Photo => format!("<a href=\"{src}\"><img src=\"{src}\" alt=\"{}\"></a>", kind_text(info.kind)),
                MediaKind::Sticker if rel.ends_with(".webp") => format!("<img class=sticker src=\"{src}\" alt=\"{}\">", escape(&name)),
                MediaKind::Video => format!("<video controls preload=metadata src=\"{src}\"></video>"),
                MediaKind::Voice | MediaKind::Audio => format!("<audio controls preload=metadata src=\"{src}\"></audio>"),
                _ => format!("<a class=file href=\"{src}\">{}</a> <span class=meta>{}</span>", escape(&name), fmt_size(*size)),
            }
        }
        Attachment::Skipped(s) => format!("<div class=skip>{}: {} ({})</div>", kind_text(info.kind), escape(&name), skip_text(*s)),
        Attachment::None => format!("<div class=skip>{}: {}</div>", kind_text(info.kind), escape(&name)),
    }
}

const STYLE: &str = "body{background:#111;color:#eee;font:15px/1.45 'Segoe UI',sans-serif;max-width:720px;margin:0 auto;padding:16px}\
.msg{background:#1f1f21;border-radius:14px;padding:8px 12px;margin:6px 0;width:fit-content;max-width:85%}\
.out{background:#2b5278;margin-left:auto}.who{font-weight:600;color:#7ab3ff}.meta,.skip{color:#999;font-size:12px}\
.day,.service{text-align:center;color:#999;font-size:13px;margin:12px}.text{white-space:pre-wrap;overflow-wrap:anywhere}\
img,video{max-width:100%;max-height:360px;border-radius:10px;display:block}.sticker{max-height:160px}a{color:#7ab3ff}\
nav{display:flex;justify-content:space-between;margin:16px 0}blockquote{margin:4px 0;padding-left:8px;border-left:2px solid #7ab3ff}";

fn page_name(i: usize) -> String {
    if i == 0 { "messages.html".into() } else { format!("messages{}.html", i + 1) }
}

fn page_of(firsts: &[i32], id: i32) -> usize {
    firsts.partition_point(|f| *f <= id).saturating_sub(1)
}

fn message_html(r: &Record, firsts: &[i32], page: usize, offset: i64, out: &mut String) {
    let m: &Msg = &r.msg;
    if let Some(service) = &m.service {
        let _ = write!(out, "<div class=service id=m{}>{}</div>\n", m.id, escape(service));
        return;
    }
    let side = if m.outgoing { "msg out" } else { "msg" };
    let _ = write!(out, "<div class=\"{side}\" id=m{}>\n<div class=who>{}</div>\n", m.id, escape(&m.sender));
    if let Some(from) = &m.forwarded {
        let who = if from.is_empty() { tr("неизвестно", "unknown").to_string() } else { from.clone() };
        let _ = write!(out, "<blockquote class=meta>{} {}</blockquote>\n", tr("Переслано от", "Forwarded from"), escape(&who));
    }
    // 0: отвечали на сообщение из другого чата, ссылаться в выгрузке не на что.
    if let Some(to) = m.reply_to.filter(|to| *to != 0) {
        let target = page_of(firsts, to);
        let file = if target == page { String::new() } else { page_name(target) };
        let _ = write!(out, "<div class=meta><a href=\"{file}#m{to}\">{}</a></div>\n", tr("В ответ на сообщение", "In reply to a message"));
    }
    out.push_str(&attachment_html(r));
    if !m.text.is_empty() {
        let _ = write!(out, "<div class=text>{}</div>\n", rich(&m.text, &m.spans));
    }
    if let Some(link) = &m.link {
        let title = if link.title.is_empty() { &link.url } else { &link.title };
        let _ = write!(out, "<blockquote><b>{}</b><br>{}</blockquote>\n", escape(title), escape(&link.description));
    }
    let reactions: Vec<String> = m.reactions.iter().map(|x| {
        // Кастомную картинкой в выгрузку не положить.
        let emoji = if crate::reactions::custom_id(&x.emoji).is_some() { "✨" } else { &x.emoji };
        format!("{} {}", escape(emoji), x.count)
    }).collect();
    if !reactions.is_empty() {
        let _ = write!(out, "<div class=meta>{}</div>\n", reactions.join("  "));
    }
    let edited = if m.edited { tr("изменено · ", "edited · ") } else { "" };
    let _ = write!(out, "<div class=meta>{edited}{}</div>\n</div>\n", fmt_time_with(m.date, offset));
}

fn write_file(path: &Path, text: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

pub fn html(dir: &Path, title: &str, records: &[Record], offset: i64) -> io::Result<()> {
    let pages: Vec<&[Record]> = if records.is_empty() { vec![&[]] } else { records.chunks(PAGE).collect() };
    let firsts: Vec<i32> = pages.iter().filter_map(|p| p.first().map(|r| r.msg.id)).collect();
    let title = escape(title);
    for (i, page) in pages.iter().enumerate() {
        let mut out = format!(
            "<!doctype html>\n<html><head><meta charset=utf-8>\n<meta http-equiv=Content-Security-Policy content=\"default-src 'self' file:; style-src 'unsafe-inline'; script-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'\">\n<meta name=viewport content=\"width=device-width\">\n<title>{title}</title>\n<style>{STYLE}</style></head><body>\n<h2>{title}</h2>\n"
        );
        let mut day = String::new();
        for r in *page {
            let now = fmt_date_with(r.msg.date, offset);
            if now != day {
                let _ = write!(out, "<div class=day>{now}</div>\n");
                day = now;
            }
            message_html(r, &firsts, i, offset, &mut out);
        }
        out.push_str("<nav>");
        if i > 0 {
            let _ = write!(out, "<a href=\"{}\">{}</a>", page_name(i - 1), tr("← Раньше", "← Earlier"));
        }
        out.push_str("<span></span>");
        if i + 1 < pages.len() {
            let _ = write!(out, "<a href=\"{}\">{}</a>", page_name(i + 1), tr("Позже →", "Later →"));
        }
        out.push_str("</nav>\n</body></html>\n");
        write_file(&dir.join(page_name(i)), out.as_bytes())?;
    }
    Ok(())
}

pub fn json(dir: &Path, o: &Options, records: &[Record], exported_at: i64) -> io::Result<()> {
    use serde_json::{Value, json};
    let messages: Vec<Value> = records
        .iter()
        .map(|r| {
            let m = &r.msg;
            let media = m.media.as_ref().map(|i| {
                let (file, skipped) = match &r.attachment {
                    Attachment::Saved { rel, .. } => (Some(rel.as_str()), None),
                    Attachment::Skipped(s) => (None, Some(skip_text(*s))),
                    Attachment::None => (None, None),
                };
                json!({"kind": i.kind, "name": i.label, "size": i.size, "duration": i.duration, "file": file, "skipped": skipped})
            });
            let skipped = match r.attachment {
                Attachment::Skipped(s) if media.is_none() => Some(skip_text(s)),
                _ => None,
            };
            json!({
                "id": m.id, "date": m.date, "from": m.sender, "outgoing": m.outgoing, "text": m.text,
                "entities": m.spans, "reply_to": m.reply_to, "forwarded_from": m.forwarded, "edited": m.edited,
                "service": m.service, "reactions": m.reactions, "link": m.link, "topic": m.topic,
                "media": media, "skipped": skipped,
            })
        })
        .collect();
    let all = json!({"name": o.title, "chat_id": o.chat, "exported_at": exported_at, "messages": messages});
    write_file(&dir.join("result.json"), &serde_json::to_vec_pretty(&all)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_links_stay_text() {
        for bad in ["javascript:alert(1)", "JaVaScRiPt:x", "java\nscript:x", "  javascript:x", "data:text/html,x", "file:///c:/x", "vbscript:x", "//evil.example", "../x.html"] {
            assert_eq!(safe_href(bad), None, "{bad}");
        }
        assert_eq!(safe_href("https://a.example/?q=1").as_deref(), Some("https://a.example/?q=1"));
        assert_eq!(safe_href("example.com/a").as_deref(), Some("https://example.com/a"));
    }

    #[test]
    fn text_cannot_become_code() {
        let text = "<script>alert('x')</script>";
        let out = rich(text, &[]);
        assert!(!out.contains('<') && !out.contains('\''), "{out}");
        let spans = [Span { range: 0..8, kind: SpanKind::Link("https://a.example/\"><script>".into()) }];
        let out = rich(text, &spans);
        assert!(!out.contains("\"><script"), "{out}");
    }

    #[test]
    fn overlapping_spans_stay_balanced() {
        let spans = [
            Span { range: 0..8, kind: SpanKind::Bold },
            Span { range: 4..12, kind: SpanKind::Italic },
            Span { range: 1..3, kind: SpanKind::Code },
            Span { range: 100..200, kind: SpanKind::Bold },
        ];
        let out = rich("приветик мир", &spans);
        for t in ["b", "i", "code"] {
            assert_eq!(out.matches(&format!("<{t}>")).count(), out.matches(&format!("</{t}>")).count(), "{out}");
        }
    }
}
