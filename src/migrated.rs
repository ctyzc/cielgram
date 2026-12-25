//! Старая переписка обычной группы, ставшей супергруппой: показывается в одной ленте с новой.
//!
//! Номера сообщений у двух чатов свои и пересекаются. Поэтому сообщение из старой группы получает
//! в ленте отрицательный номер: порядок сохраняется, все старые идут раньше новых, и по знаку
//! видно, в какой чат отправлять правку, удаление или реакцию.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, MutexGuard},
};

/// Номер в ленте для сообщения из старой группы.
pub fn old_id(real: i32) -> i32 {
    real.wrapping_add(i32::MIN)
}

pub fn is_old(id: i32) -> bool {
    id < 0
}

/// Настоящий номер у Telegram.
pub fn real(id: i32) -> i32 {
    if is_old(id) { id.wrapping_sub(i32::MIN) } else { id }
}

/// Откуда читать выгрузку после сообщения `after`: идти ли по старой группе и с какого
/// настоящего номера (0 — с начала этого чата).
pub fn resume(after: i32, joined: bool) -> (bool, i32) {
    if is_old(after) && joined { (true, real(after)) } else { (false, after.max(0)) }
}

/// Делит выбранные в ленте на старые (уже с настоящими номерами у Telegram) и новые:
/// одинаковые номера из двух чатов не должны попасть в один запрос.
pub fn split(ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
    let (old, new): (Vec<i32>, Vec<i32>) = ids.into_iter().partition(|id| is_old(*id));
    (old.into_iter().map(real).collect(), new)
}

/// Обычная группа, из которой получилась супергруппа.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Old {
    /// Номер чата в списке (как у любой обычной группы, отрицательный).
    pub chat: i64,
    /// Последнее сообщение, оставшееся в старой группе.
    pub max_id: i32,
}

/// Что известно о супергруппах за этот запуск; `None` — она ни из чего не получалась.
#[derive(Default)]
pub struct Links(HashMap<i64, Option<Old>>);

/// Сообщение так, как его показывает лента.
#[derive(Debug, PartialEq)]
pub struct Shown {
    pub chat: i64,
    pub id: i32,
    pub reply_to: Option<i32>,
}

impl Links {
    pub fn set(&mut self, chat: i64, old: Option<Old>) {
        self.0.insert(chat, old);
    }

    /// `None` — ещё не спрашивали.
    pub fn get(&self, chat: i64) -> Option<Option<Old>> {
        self.0.get(&chat).copied()
    }

    pub fn old_of(&self, chat: i64) -> Option<Old> {
        self.get(chat).flatten()
    }

    fn new_of(&self, old: i64) -> Option<i64> {
        self.0.iter().find(|(_, o)| o.is_some_and(|o| o.chat == old)).map(|(new, _)| *new)
    }

    /// Супергруппы, у которых есть старая переписка.
    pub fn joined(&self) -> Vec<i64> {
        self.0.iter().filter(|(_, o)| o.is_some()).map(|(new, _)| *new).collect()
    }

    /// `reply_chat` — чат, на сообщение из которого отвечают, если это не тот же самый.
    /// Ответ на сообщение из постороннего чата получает номер 0: номера там свои, и под тем же
    /// номером здесь лежит чужой текст.
    pub fn shown(&self, chat: i64, id: i32, reply_to: Option<i32>, reply_chat: Option<i64>) -> Shown {
        let foreign = reply_chat.is_some_and(|r| r != chat);
        if let Some(new) = self.new_of(chat) {
            return Shown { chat: new, id: old_id(id), reply_to: reply_to.map(|r| if foreign { 0 } else { old_id(r) }) };
        }
        let into_old = reply_chat.is_some() && reply_chat == self.old_of(chat).map(|o| o.chat);
        Shown { chat, id, reply_to: reply_to.map(|r| if into_old { old_id(r) } else if foreign { 0 } else { r }) }
    }
}

pub fn links() -> MutexGuard<'static, Links> {
    static LINKS: LazyLock<Mutex<Links>> = LazyLock::new(Default::default);
    LINKS.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn links() -> Links {
        let mut l = Links::default();
        l.set(-100, Some(Old { chat: -7, max_id: 500 }));
        l.set(-200, None);
        l
    }

    #[test]
    fn old_ids_keep_their_order_and_never_meet_new_ones() {
        assert!(old_id(1) < old_id(2) && old_id(i32::MAX) < 0 && old_id(1) < 1);
        for id in [1, 500, i32::MAX] {
            assert_eq!(real(old_id(id)), id);
            assert_eq!(real(id), id);
        }
    }

    #[test]
    fn an_export_goes_on_from_the_right_chat() {
        assert_eq!(resume(i32::MIN, true), (true, 0));
        assert_eq!(resume(old_id(500), true), (true, 500));
        assert_eq!(resume(3, true), (false, 3));
        assert_eq!(resume(i32::MIN, false), (false, 0));
    }

    #[test]
    fn a_selection_with_the_same_number_in_both_chats_stays_apart() {
        assert_eq!(split(vec![old_id(40), old_id(41), 40]), (vec![40, 41], vec![40]));
        assert_eq!(split(vec![7]), (vec![], vec![7]));
    }

    #[test]
    fn a_message_from_the_old_group_shows_up_in_the_new_one() {
        let shown = links().shown(-7, 40, Some(39), None);
        assert_eq!(shown, Shown { chat: -100, id: old_id(40), reply_to: Some(old_id(39)) });
    }

    #[test]
    fn replies_point_into_the_right_chat() {
        let l = links();
        // Тот же номер в новой и в старой группе — разные сообщения.
        assert_eq!(l.shown(-100, 40, Some(5), None).reply_to, Some(5));
        assert_eq!(l.shown(-100, 40, Some(5), Some(-7)).reply_to, Some(old_id(5)));
        // Ответ на сообщение из постороннего чата не указывает ни на одно здешнее.
        assert_eq!(l.shown(-100, 40, Some(5), Some(-8)).reply_to, Some(0));
        assert_eq!(l.shown(-200, 40, Some(5), Some(-7)).reply_to, Some(0));
        assert_eq!(l.shown(-200, 40, Some(5), Some(-200)).reply_to, Some(5));
    }

    #[test]
    fn unknown_and_plain_chats_are_left_alone() {
        let l = links();
        assert_eq!(l.shown(42, 3, None, None), Shown { chat: 42, id: 3, reply_to: None });
        assert_eq!((l.get(42), l.get(-200)), (None, Some(None)));
        assert_eq!(l.joined(), vec![-100]);
    }
}
