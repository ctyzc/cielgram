//! Звук чатов, как его хранит Telegram: общие настройки для личных чатов, групп и каналов
//! и своя настройка у отдельного чата. Чат без своей настройки живёт по общей.
//! Срок «без звука до …» Telegram сам не отменяет и о его конце не сообщает: считаем по часам.

use std::collections::HashMap;

use grammers_client::tl;
use grammers_session::types::PeerId;

use crate::model::ChatKind;

/// К какой из трёх общих настроек относится чат.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Scope {
    Users,
    Groups,
    Channels,
}

impl Scope {
    pub fn of(kind: ChatKind) -> Self {
        match kind {
            ChatKind::Contact | ChatKind::NonContact | ChatKind::Bot => Self::Users,
            ChatKind::Group => Self::Groups,
            ChatKind::Channel => Self::Channels,
        }
    }
}

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
struct One {
    /// `None` — настройка пришла раньше самого чата, и чей он, пока неизвестно.
    scope: Option<Scope>,
    /// Свой срок; `None` — как в общей настройке, 0 — звук включён вопреки ей.
    own: Option<i32>,
    /// Что в последний раз сообщили наружу.
    muted: bool,
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Rules {
    users: i32,
    groups: i32,
    channels: i32,
    chats: HashMap<i64, One>,
}

impl Rules {
    fn muted_at(&self, one: &One, now: i64) -> bool {
        let shared = match one.scope {
            Some(Scope::Users) => self.users,
            Some(Scope::Groups) => self.groups,
            Some(Scope::Channels) => self.channels,
            None => 0,
        };
        i64::from(one.own.unwrap_or(shared)) > now
    }

    fn put(&mut self, chat: i64, mut one: One, now: i64) -> bool {
        one.muted = self.muted_at(&one, now);
        self.chats.insert(chat, one);
        one.muted
    }

    /// Чат из списка вместе с его настройкой. Возвращает, без звука ли он.
    pub fn listed(&mut self, chat: i64, scope: Scope, own: Option<i32>, now: i64) -> bool {
        self.put(chat, One { scope: Some(scope), own, muted: false }, now)
    }

    /// Сообщение из чата. Если чат ещё не встречался, заводит его по общей настройке
    /// и возвращает, без звука ли он.
    pub fn newcomer(&mut self, chat: i64, scope: Scope, now: i64) -> Option<bool> {
        let mut one = self.chats.get(&chat).copied().unwrap_or_default();
        if one.scope.is_some() {
            return None;
        }
        one.scope = Some(scope);
        Some(self.put(chat, one, now))
    }

    /// Свою настройку чата поменяли: здесь или на другом устройстве.
    pub fn set_own(&mut self, chat: i64, own: Option<i32>, now: i64) -> bool {
        let mut one = self.chats.get(&chat).copied().unwrap_or_default();
        one.own = own;
        self.put(chat, one, now)
    }

    pub fn set_shared(&mut self, scope: Scope, until: Option<i32>) {
        let slot = match scope {
            Scope::Users => &mut self.users,
            Scope::Groups => &mut self.groups,
            Scope::Channels => &mut self.channels,
        };
        *slot = until.unwrap_or(0);
    }

    /// Все известные чаты и без звука ли они: кэш списка мог от этого отстать.
    pub fn all(&self, now: i64) -> Vec<(i64, bool)> {
        self.chats.iter().map(|(chat, one)| (*chat, self.muted_at(one, now))).collect()
    }

    /// У кого звук переменился с прошлого раза: сменили общую настройку или кончился срок.
    pub fn changes(&mut self, now: i64) -> Vec<(i64, bool)> {
        let changed: Vec<(i64, bool)> =
            self.chats.iter().map(|(chat, one)| (*chat, self.muted_at(one, now), one.muted)).filter(|(_, is, was)| is != was).map(|(chat, is, _)| (chat, is)).collect();
        for (chat, muted) in &changed {
            if let Some(one) = self.chats.get_mut(chat) {
                one.muted = *muted;
            }
        }
        changed
    }

    /// Обновление о настройках уведомлений. `None` — обновление не о них.
    pub fn apply(&mut self, update: &tl::enums::Update, now: i64) -> Option<Vec<(i64, bool)>> {
        use tl::enums::NotifyPeer as P;
        let tl::enums::Update::NotifySettings(x) = update else { return None };
        let tl::enums::PeerNotifySettings::Settings(s) = &x.notify_settings;
        match &x.peer {
            P::Peer(p) => {
                let chat = match &p.peer {
                    tl::enums::Peer::User(x) => PeerId::user_unchecked(x.user_id),
                    tl::enums::Peer::Chat(x) => PeerId::chat_unchecked(x.chat_id),
                    tl::enums::Peer::Channel(x) => PeerId::channel_unchecked(x.channel_id),
                }
                .bot_api_dialog_id_unchecked();
                let muted = self.set_own(chat, s.mute_until, now);
                // Сообщаем и без перемены: окно могло узнать о звуке из старого кэша.
                return Some(vec![(chat, muted)]);
            }
            P::NotifyUsers => self.set_shared(Scope::Users, s.mute_until),
            P::NotifyChats => self.set_shared(Scope::Groups, s.mute_until),
            P::NotifyBroadcasts => self.set_shared(Scope::Channels, s.mute_until),
            // Отдельные темы форума пока не различаем.
            _ => return None,
        }
        Some(self.changes(now))
    }
}

#[cfg(test)]
mod tests {
    use super::{Rules, Scope, tl};

    const NOW: i64 = 1000;

    fn update(peer: tl::enums::NotifyPeer, mute_until: Option<i32>) -> tl::enums::Update {
        let settings = tl::types::PeerNotifySettings {
            show_previews: None,
            silent: None,
            mute_until,
            ios_sound: None,
            android_sound: None,
            other_sound: None,
            stories_muted: None,
            stories_hide_sender: None,
            stories_ios_sound: None,
            stories_android_sound: None,
            stories_other_sound: None,
        };
        tl::types::UpdateNotifySettings { peer, notify_settings: settings.into() }.into()
    }

    #[test]
    fn a_chat_follows_the_shared_setting_until_it_has_its_own() {
        let mut r = Rules::default();
        r.set_shared(Scope::Channels, Some(i32::MAX));
        assert!(r.listed(-1, Scope::Channels, None, NOW), "каналы заглушены все разом");
        assert!(!r.listed(-2, Scope::Channels, Some(0), NOW), "исключение: этот канал со звуком");
        assert!(!r.listed(-3, Scope::Groups, None, NOW), "группы настроены отдельно");
        assert!(r.listed(5, Scope::Users, Some(i32::MAX), NOW));
    }

    #[test]
    fn a_shared_setting_changed_elsewhere_reaches_every_chat() {
        let mut r = Rules::default();
        r.listed(-1, Scope::Channels, None, NOW);
        r.listed(-2, Scope::Channels, Some(0), NOW);
        r.listed(7, Scope::Users, None, NOW);
        let off = update(tl::enums::NotifyPeer::NotifyBroadcasts, Some(i32::MAX));
        assert_eq!(r.apply(&off, NOW), Some(vec![(-1, true)]));
        let on = update(tl::enums::NotifyPeer::NotifyBroadcasts, Some(0));
        assert_eq!(r.apply(&on, NOW), Some(vec![(-1, false)]));
    }

    #[test]
    fn a_timed_mute_ends_by_the_clock() {
        let mut r = Rules::default();
        assert!(r.listed(-1, Scope::Channels, Some(2000), NOW));
        assert!(r.changes(1999).is_empty());
        assert_eq!(r.changes(2000), [(-1, false)]);
        assert!(r.changes(2001).is_empty());
    }

    #[test]
    fn a_new_chat_gets_the_shared_setting_once() {
        let mut r = Rules::default();
        r.set_shared(Scope::Channels, Some(i32::MAX));
        assert_eq!(r.newcomer(-9, Scope::Channels, NOW), Some(true));
        assert_eq!(r.newcomer(-9, Scope::Channels, NOW), None);
    }
}
