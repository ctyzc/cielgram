//! Какие реакции предлагать и что отправлять. Без сети и без окна.
//!
//! Реакция — это строка: обычный эмодзи или `custom:<номер документа>` для кастомного.

use crate::model::Reaction;

const CUSTOM: &str = "custom:";
/// Сколько реакций видно в меню сообщения сразу.
pub const QUICK: usize = 7;
/// Разных реакций на сообщении, если чат не задал своё число.
pub const UNIQUE: usize = 11;

pub fn custom(id: i64) -> String {
    format!("{CUSTOM}{id}")
}

pub fn custom_id(reaction: &str) -> Option<i64> {
    reaction.strip_prefix(CUSTOM)?.parse().ok()
}

/// Что разрешено в чате.
#[derive(Clone, Debug, PartialEq)]
pub enum Allowed {
    Off,
    /// Все обычные; `custom` — и любые кастомные (для Premium).
    All { custom: bool },
    /// Только перечисленные. Кастомные из списка канала или группы доступны всем.
    Some(Vec<String>),
}

/// Что может поставить эта учётная запись в этом чате.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offer {
    pub quick: Vec<String>,
    pub all: Vec<String>,
    /// Больше стольких разных реакций на сообщении не бывает.
    pub unique: usize,
    /// Реакции здесь поставить нельзя вовсе, даже уже стоящие.
    pub closed: bool,
}

/// `standard` — включённые реакции сервера, доступные записи; `favorite` — частые и недавние.
pub fn offer(allowed: &Allowed, standard: &[String], favorite: &[String], premium: bool, saved: bool, unique: usize) -> Offer {
    // В «Избранном» реакции — это метки, а они только для Premium.
    let closed = saved && !premium;
    let mut all: Vec<String> = match allowed {
        _ if closed => Vec::new(),
        Allowed::Off => Vec::new(),
        Allowed::All { custom } => {
            let mine = favorite.iter().filter(|r| *custom && premium && custom_id(r).is_some());
            standard.iter().chain(mine).cloned().collect()
        }
        Allowed::Some(list) => list.iter().filter(|r| custom_id(r).is_some() || standard.contains(r)).cloned().collect(),
    };
    dedup(&mut all);
    let mut quick: Vec<String> = favorite.iter().filter(|r| all.contains(r)).chain(&all).cloned().collect();
    dedup(&mut quick);
    quick.truncate(QUICK);
    Offer { quick, all, unique, closed }
}

fn dedup(list: &mut Vec<String>) {
    let mut seen = std::collections::HashSet::new();
    list.retain(|r| seen.insert(r.clone()));
}

/// Меню конкретного сообщения: уже стоящую реакцию можно поддержать или снять, а когда разных
/// набралось сколько можно, новую не добавить.
pub fn for_message(offer: &Offer, on: &[Reaction]) -> (Vec<String>, Vec<String>) {
    if offer.closed {
        return Default::default();
    }
    if offer.all.is_empty() {
        // Реакции выключили: снять свою всё ещё можно.
        let mine: Vec<String> = on.iter().filter(|r| r.mine).map(|r| r.emoji.clone()).collect();
        return (mine.iter().take(QUICK).cloned().collect(), mine);
    }
    let present: Vec<String> = on.iter().map(|r| r.emoji.clone()).collect();
    if present.len() >= offer.unique {
        return (present.iter().take(QUICK).cloned().collect(), present);
    }
    let mut all = offer.all.clone();
    all.extend(present);
    dedup(&mut all);
    (offer.quick.clone(), all)
}

/// Свои реакции после щелчка, в порядке добавления: сервер принимает весь набор разом,
/// и лишние сверх `limit` выбывают начиная с самых старых.
pub fn next_set(mut mine: Vec<String>, reaction: &str, remove: bool, limit: usize) -> Vec<String> {
    mine.retain(|r| r != reaction);
    if !remove {
        mine.push(reaction.to_string());
    }
    let extra = mine.len().saturating_sub(limit);
    mine.split_off(extra)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn on(emoji: &str, mine: bool) -> Reaction {
        Reaction { emoji: emoji.into(), count: 1, mine }
    }

    #[test]
    fn custom_round_trip() {
        assert_eq!(custom_id(&custom(-5)), Some(-5));
        assert_eq!(custom_id("👍"), None);
    }

    #[test]
    fn all_adds_custom_only_for_premium_and_when_allowed() {
        let (std, fav) = (list(&["👍", "🔥", "🎉"]), list(&["custom:7", "🎉"]));
        let get = |custom, premium| offer(&Allowed::All { custom }, &std, &fav, premium, false, 11);
        assert_eq!(get(true, true).all, list(&["👍", "🔥", "🎉", "custom:7"]));
        assert_eq!(get(true, true).quick, list(&["custom:7", "🎉", "👍", "🔥"]));
        assert_eq!(get(true, false).all, std);
        assert_eq!(get(false, true).all, std);
    }

    #[test]
    fn chat_list_limits_the_choice() {
        let allowed = Allowed::Some(list(&["🔥", "custom:3", "💩"]));
        let o = offer(&allowed, &list(&["👍", "🔥"]), &list(&["👍"]), false, false, 11);
        // 💩 сервер выключил; кастомную из списка чата можно и без Premium.
        assert_eq!(o.all, list(&["🔥", "custom:3"]));
        assert_eq!(o.quick, o.all);
    }

    #[test]
    fn saved_messages_and_switched_off_chats() {
        let std = list(&["👍"]);
        let saved = offer(&Allowed::All { custom: true }, &std, &[], false, true, 11);
        assert!(for_message(&saved, &[on("👍", true)]).1.is_empty());
        assert_eq!(offer(&Allowed::All { custom: true }, &std, &[], true, true, 11).all, std);
        let off = offer(&Allowed::Off, &std, &[], true, false, 11);
        assert_eq!(for_message(&off, &[on("👍", false), on("🔥", true)]).1, list(&["🔥"]));
    }

    #[test]
    fn a_full_message_takes_no_new_reaction() {
        let o = offer(&Allowed::All { custom: false }, &list(&["👍", "🔥", "🎉"]), &[], false, false, 2);
        assert_eq!(for_message(&o, &[on("🎉", false), on("custom:1", false)]).1, list(&["🎉", "custom:1"]));
        assert_eq!(for_message(&o, &[on("custom:1", false)]).1, list(&["👍", "🔥", "🎉", "custom:1"]));
    }

    #[test]
    fn own_set_keeps_the_newest_within_the_limit() {
        assert_eq!(next_set(list(&["👍"]), "🔥", false, 1), list(&["🔥"]));
        assert_eq!(next_set(list(&["a", "b", "c"]), "d", false, 3), list(&["b", "c", "d"]));
        assert_eq!(next_set(list(&["a", "b"]), "a", true, 3), list(&["b"]));
        assert_eq!(next_set(list(&["a"]), "a", false, 3), list(&["a"]));
    }
}
