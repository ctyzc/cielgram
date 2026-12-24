//! Поиск по всему Telegram и открытые ссылки `t.me`: чистые правила.

use crate::model::Chat;

/// Найденное в Telegram, чего может не быть в списке чатов.
#[derive(Clone, Debug)]
pub struct Found {
    pub chat: Chat,
    /// Канал или группа, где меня нет: вместо поля ввода кнопка «Вступить».
    pub outside: bool,
    /// Писать туда мне нельзя.
    pub readonly: bool,
}

/// С какой длины запрос уходит в Telegram: короче он почти всегда ничего не находит.
pub const MIN_QUERY: usize = 3;

/// Запрос из строки поиска: без пробелов по краям и без `@`. `None` — искать в Telegram нечего.
pub fn query(typed: &str) -> Option<String> {
    let q = typed.trim().trim_start_matches('@').to_lowercase();
    (q.chars().count() >= MIN_QUERY).then_some(q)
}

/// Имя и номер сообщения из открытой ссылки `t.me/<имя>` или `t.me/<имя>/<номер>`.
/// Приглашения, наборы стикеров, прокси и ссылки с параметрами сюда не относятся.
pub fn public_link(url: &str) -> Option<(String, Option<i32>)> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).unwrap_or(url);
    let rest = rest.strip_prefix("t.me/").or_else(|| rest.strip_prefix("telegram.me/"))?;
    let rest = rest.strip_suffix("?single").unwrap_or(rest).trim_end_matches('/');
    let mut parts = rest.split('/');
    let name = parts.next()?;
    let reserved = ["joinchat", "addstickers", "addemoji", "addlist", "addtheme", "share", "proxy", "socks", "setlanguage", "login", "invoice", "boost", "giftcode", "contact"];
    let good = name.len() >= 4
        && name.len() <= 32
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !reserved.iter().any(|r| name.eq_ignore_ascii_case(r));
    if !good {
        return None;
    }
    let msg = match parts.next() {
        None => None,
        Some(n) => Some(n.parse().ok().filter(|n| *n > 0)?),
    };
    parts.next().is_none().then(|| (name.to_string(), msg))
}

#[cfg(test)]
mod tests {
    use super::{public_link, query};

    #[test]
    fn links() {
        assert_eq!(public_link("https://t.me/durov"), Some(("durov".into(), None)));
        assert_eq!(public_link("t.me/durov/142?single"), Some(("durov".into(), Some(142))));
        for other in [
            "https://t.me/+AbCdEf", "https://t.me/joinchat/AbCd", "https://t.me/addstickers/set", "https://t.me/proxy?server=a",
            "https://t.me/c/123/4", "https://t.me/durov/abc", "https://t.me/bot_name?start=1", "https://evil.example/t.me/durov",
        ] {
            assert_eq!(public_link(other), None, "{other}");
        }
    }

    #[test]
    fn queries() {
        assert_eq!(query("  @Durov "), Some("durov".into()));
        assert_eq!(query("аня"), Some("аня".into()));
        assert_eq!(query("ab"), None);
    }
}
