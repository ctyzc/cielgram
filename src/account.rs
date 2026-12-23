//! Аккаунт Telegram: активные устройства, кто что видит и чёрный список.
//! Здесь только данные и правила; запросы в `tg/account.rs`, окна в `ui/account.rs`.

use std::collections::HashMap;

use crate::{groups::Person, lang::tr};

/// Один вход в аккаунт.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    /// Ключ сеанса для завершения; у текущего — 0.
    pub hash: i64,
    pub current: bool,
    pub app: String,
    pub device: String,
    pub country: String,
    pub region: String,
    pub ip: String,
    /// Когда был активен, unix-время.
    pub active: i64,
    /// Вход начат, но облачный пароль ещё не введён.
    pub incomplete: bool,
}

impl Session {
    /// «Москва, Россия · 1.2.3.4»; в режиме стримера пусто.
    pub fn place(&self, hide: bool) -> String {
        if hide {
            return String::new();
        }
        let region = if self.region == self.country { "" } else { &self.region };
        let place = [region, &self.country].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
        [place, self.ip.clone()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
    }

    /// Так сеанс называется в вопросе о завершении.
    fn title(&self, hide: bool) -> String {
        let place = self.place(hide);
        let tail = if place.is_empty() { String::new() } else { format!(", {place}") };
        format!("{} — {}{tail}", self.app, self.device)
    }
}

/// Что настраивается.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Phone,
    LastSeen,
    Photo,
    Forwards,
    Calls,
    Groups,
    Voice,
    About,
    Birthday,
    /// «Кто может найти меня по номеру»: спрашивается на странице номера, без исключений.
    FindByPhone,
}

impl Key {
    /// Строки раздела «Приватность».
    pub const ALL: [Key; 9] = [Key::Phone, Key::LastSeen, Key::Photo, Key::Forwards, Key::Calls, Key::Voice, Key::About, Key::Birthday, Key::Groups];

    /// Из чего выбирают.
    pub fn choices(self) -> &'static [Audience] {
        match self {
            Key::FindByPhone => &[Audience::Everybody, Audience::Contacts],
            _ => &Audience::ALL,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Key::Phone => tr("Номер телефона", "Phone number"),
            Key::LastSeen => tr("Время захода", "Last seen and online"),
            Key::Photo => tr("Фото профиля", "Profile photo"),
            Key::Forwards => tr("Ссылка при пересылке", "Forwarded messages"),
            Key::Calls => tr("Звонки", "Calls"),
            Key::Groups => tr("Группы и каналы", "Groups and channels"),
            Key::Voice => tr("Голосовые сообщения", "Voice messages"),
            Key::About => tr("О себе", "Bio"),
            Key::Birthday => tr("День рождения", "Date of birth"),
            Key::FindByPhone => tr("Поиск по номеру", "Find by number"),
        }
    }

    pub fn question(self) -> &'static str {
        match self {
            Key::Phone => tr("Кто видит мой номер телефона", "Who can see my phone number"),
            Key::LastSeen => tr("Кто видит, когда я был(а) в сети", "Who can see my last seen time"),
            Key::Photo => tr("Кто видит мои фото профиля", "Who can see my profile photos"),
            Key::Forwards => tr("Кто может перейти в мой профиль из пересланных сообщений", "Who can link to my account when forwarding my messages"),
            Key::Calls => tr("Кто может мне звонить", "Who can call me"),
            Key::Groups => tr("Кто может добавлять меня в группы и каналы", "Who can add me to groups and channels"),
            Key::Voice => tr("Кто может присылать мне голосовые и видеосообщения", "Who can send me voice and video messages"),
            Key::About => tr("Кто видит «о себе» в моём профиле", "Who can see my bio"),
            Key::Birthday => tr("Кто видит мой день рождения", "Who can see my date of birth"),
            Key::FindByPhone => tr("Кто может найти меня по номеру", "Who can find me by my number"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Audience {
    Everybody,
    Contacts,
    #[default]
    Nobody,
}

impl Audience {
    pub const ALL: [Audience; 3] = [Audience::Everybody, Audience::Contacts, Audience::Nobody];

    pub fn title(self) -> &'static str {
        match self {
            Audience::Everybody => tr("Все", "Everybody"),
            Audience::Contacts => tr("Мои контакты", "My contacts"),
            Audience::Nobody => tr("Никто", "Nobody"),
        }
    }
}

/// Кто указан в исключениях.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Who {
    /// Человек, по его id.
    User(i64),
    /// Участники группы, по «голому» id чата.
    Chat(i64),
}

/// Голый id группы из id чата в списке.
pub fn bare_chat(id: i64) -> i64 {
    const CHANNEL: i64 = 1_000_000_000_000;
    if id <= -CHANNEL { -id - CHANNEL } else { id.abs() }
}

/// Прочие исключения, которые здесь не редактируются, но обязаны пережить сохранение.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extra {
    CloseFriends,
    Premium,
    AllowBots,
    DisallowBots,
}

/// Одна настройка целиком: сервер принимает её только целиком.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rules {
    pub audience: Audience,
    /// «Всегда разрешать».
    pub allow: Vec<Who>,
    /// «Никогда не разрешать».
    pub deny: Vec<Who>,
    pub extra: Vec<Extra>,
}

impl Rules {
    /// Добавляет в один список и убирает из другого.
    pub fn with(&self, who: Who, allow: bool) -> Rules {
        let mut out = self.without(who);
        if allow { out.allow.push(who) } else { out.deny.push(who) }
        out
    }

    pub fn without(&self, who: Who) -> Rules {
        let mut out = self.clone();
        out.allow.retain(|w| *w != who);
        out.deny.retain(|w| *w != who);
        out
    }

    /// «Мои контакты (+2, −1)»: исключения, которые при этом выборе что-то значат.
    pub fn summary(&self) -> String {
        let mut marks = Vec::new();
        if self.audience != Audience::Everybody && !self.allow.is_empty() {
            marks.push(format!("+{}", self.allow.len()));
        }
        if self.audience != Audience::Nobody && !self.deny.is_empty() {
            marks.push(format!("−{}", self.deny.len()));
        }
        match marks.is_empty() {
            true => self.audience.title().to_string(),
            false => format!("{} ({})", self.audience.title(), marks.join(", ")),
        }
    }
}

/// К чему относится запрос и отказ по нему.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Area {
    Sessions,
    Privacy(Key),
    Blocked,
    Contacts,
    /// Кнопка в профиле этого чата.
    Profile(i64),
}

#[derive(Clone, Debug)]
pub enum Request {
    Sessions,
    EndSession { hash: i64 },
    EndOthers,
    Privacy { key: Key },
    SetPrivacy { key: Key, rules: Rules },
    Contacts,
    Blocked,
    /// Заблокирован ли собеседник этого чата.
    Status { chat: i64 },
    Block { chat: i64 },
    Unblock { id: i64 },
}

#[derive(Debug)]
pub enum Reply {
    Sessions(Vec<Session>),
    Privacy { key: Key, rules: Rules, names: Vec<(Who, String)> },
    Contacts(Vec<Person>),
    Blocked(Vec<Person>),
    /// `None` — этот чат блокировать нельзя (например, «Избранное»).
    Status { chat: i64, blocked: Option<bool> },
    Failed { area: Area, error: String },
}

/// Что известно окну. Значения появляются только из ответов сервера.
#[derive(Default)]
pub struct State {
    pub sessions: Option<Vec<Session>>,
    pub rules: HashMap<Key, Rules>,
    /// Выбранное, но ещё не подтверждённое сервером.
    pub pending: HashMap<Key, Rules>,
    pub names: HashMap<Who, String>,
    pub contacts: Option<Vec<Person>>,
    pub blocked: Option<Vec<Person>>,
    /// Внешнее `None` — спрошено, ответа ещё нет.
    pub status: HashMap<i64, Option<Option<bool>>>,
    /// Идёт завершение сеанса.
    pub ending: bool,
    pub errors: HashMap<Area, String>,
}

impl State {
    /// Что рисовать: выбранное, пока сервер думает, иначе то, что на нём.
    pub fn shown(&self, key: Key) -> Option<&Rules> {
        self.pending.get(&key).or_else(|| self.rules.get(&key))
    }

    pub fn apply(&mut self, reply: Reply) {
        match reply {
            Reply::Sessions(mut list) => {
                list.sort_by_key(|s| (!s.current, std::cmp::Reverse(s.active)));
                self.sessions = Some(list);
                // Отказ завершить сеанс остаётся виден, хотя список после него перечитан.
                self.ending = false;
            }
            Reply::Privacy { key, rules, names } => {
                self.names.extend(names);
                self.rules.insert(key, rules);
                self.pending.remove(&key);
            }
            Reply::Contacts(list) => self.contacts = Some(list),
            Reply::Blocked(list) => {
                for (chat, status) in &mut self.status {
                    if matches!(status, Some(Some(_))) {
                        *status = Some(Some(list.iter().any(|p| p.id == *chat)));
                    }
                }
                self.blocked = Some(list);
            }
            Reply::Status { chat, blocked } => {
                self.status.insert(chat, Some(blocked));
            }
            Reply::Failed { area, error } => {
                match area {
                    // Прежнее значение возвращается само: меняли только `pending`.
                    Area::Privacy(key) => {
                        self.pending.remove(&key);
                    }
                    Area::Sessions => self.ending = false,
                    Area::Profile(chat) => {
                        if self.status.get(&chat) == Some(&None) {
                            self.status.insert(chat, Some(None));
                        }
                    }
                    Area::Blocked | Area::Contacts => {}
                }
                self.errors.insert(area, error);
            }
        }
    }
}

/// Вопрос перед завершением одного сеанса.
pub fn confirm_end(s: &Session, hide: bool) -> String {
    tf!("Завершить сеанс «{}»? На том устройстве придётся войти заново.", "Terminate the session “{}”? That device will have to sign in again.", s.title(hide))
}

/// Вопрос перед завершением всех остальных: перечисляет их.
pub fn confirm_end_others(list: &[Session], hide: bool) -> String {
    let others: Vec<String> = list.iter().filter(|s| !s.current).map(|s| s.title(hide)).collect();
    let mut named = others.iter().take(5).map(|t| format!("• {t}")).collect::<Vec<_>>().join("\n");
    if others.len() > 5 {
        named += &tf!("\n…и ещё {}", "\n…and {} more", others.len() - 5);
    }
    tf!("Завершить все остальные сеансы ({})?\n{named}\nТекущий останется.", "Terminate all other sessions ({})?\n{named}\nThis one stays.", others.len())
}

pub fn confirm_block(name: &str) -> String {
    tf!("Заблокировать «{name}»? Этот собеседник не сможет писать и звонить вам.", "Block “{name}”? They will not be able to message or call you.")
}

/// Частые отказы Telegram по-человечески.
pub fn explain(error: &str) -> String {
    let known = [
        ("FRESH_RESET_AUTHORISATION_FORBIDDEN", tr("с недавнего входа нельзя завершать другие сеансы: Telegram разрешит через сутки", "a recent sign-in cannot terminate other sessions yet: Telegram allows it after a day")),
        ("PREMIUM_ACCOUNT_REQUIRED", tr("это доступно только с Telegram Premium", "this needs Telegram Premium")),
        ("HASH_INVALID", tr("такого сеанса уже нет", "this session no longer exists")),
        ("PRIVACY_TOO_LONG", tr("слишком много исключений", "too many exceptions")),
        ("FLOOD_WAIT", tr("Telegram просит подождать: слишком много запросов", "Telegram asks to wait: too many requests")),
    ];
    known.iter().find(|(code, _)| error.contains(code)).map_or_else(|| error.to_string(), |(_, text)| text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(current: bool, app: &str, active: i64) -> Session {
        Session { hash: i64::from(!current), current, app: app.into(), device: "PC".into(), country: "Сербия".into(), ip: "1.2.3.4".into(), active, ..Default::default() }
    }

    #[test]
    fn current_session_goes_first_and_newest_next() {
        let mut state = State::default();
        state.apply(Reply::Sessions(vec![session(false, "old", 1), session(false, "new", 9), session(true, "here", 5)]));
        let order: Vec<_> = state.sessions.unwrap().into_iter().map(|s| s.app).collect();
        assert_eq!(order, ["here", "new", "old"]);
    }

    #[test]
    fn questions_name_what_they_affect() {
        let list = [session(true, "here", 1), session(false, "phone", 2)];
        let one = confirm_end(&list[1], false);
        assert!(one.contains("phone") && one.contains("Сербия") && one.contains("1.2.3.4"), "{one}");
        let all = confirm_end_others(&list, false);
        assert!(all.contains("(1)") && all.contains("phone") && !all.contains("here"), "{all}");
        assert!(!confirm_end(&list[1], true).contains("1.2.3.4"));
        assert!(confirm_block("Анна").contains("Анна"));
    }

    #[test]
    fn exception_moves_between_lists() {
        let rules = Rules { audience: Audience::Contacts, extra: vec![Extra::Premium], ..Default::default() };
        let rules = rules.with(Who::User(1), true).with(Who::Chat(1), false).with(Who::User(1), false);
        assert_eq!(rules.allow, []);
        assert_eq!(rules.deny, [Who::Chat(1), Who::User(1)]);
        assert_eq!(rules.extra, [Extra::Premium]);
        assert_eq!(rules.summary(), "Мои контакты (−2)");
        assert_eq!(rules.without(Who::User(1)).without(Who::Chat(1)).summary(), "Мои контакты");
    }

    #[test]
    fn refused_change_shows_the_old_value_with_the_reason() {
        let mut state = State::default();
        let old = Rules { audience: Audience::Contacts, ..Default::default() };
        state.apply(Reply::Privacy { key: Key::Phone, rules: old.clone(), names: Vec::new() });
        state.pending.insert(Key::Phone, Rules::default());
        assert_eq!(state.shown(Key::Phone).unwrap().audience, Audience::Nobody);
        state.apply(Reply::Failed { area: Area::Privacy(Key::Phone), error: "нет".into() });
        assert_eq!(state.shown(Key::Phone), Some(&old));
        assert_eq!(state.errors[&Area::Privacy(Key::Phone)], "нет");
    }

    #[test]
    fn profile_button_follows_the_blocked_list() {
        let mut state = State::default();
        state.apply(Reply::Status { chat: 7, blocked: Some(false) });
        state.apply(Reply::Status { chat: 8, blocked: None });
        state.apply(Reply::Blocked(vec![Person { id: 7, name: "a".into() }]));
        assert_eq!(state.status[&7], Some(Some(true)));
        assert_eq!(state.status[&8], Some(None));
    }

    #[test]
    fn bare_group_ids() {
        assert_eq!(bare_chat(-1_000_000_001_234), 1234);
        assert_eq!(bare_chat(-1234), 1234);
    }
}
