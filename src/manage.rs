//! Экран «Изменить» группы или канала: что окно просит, что получает и что кому показывать.

use std::path::PathBuf;

use crate::groups::{Kind, Person};
use crate::lang::tr;

/// Права администратора.
pub mod admin {
    pub const CHANGE_INFO: u32 = 1;
    pub const POST: u32 = 1 << 1;
    pub const EDIT: u32 = 1 << 2;
    pub const DELETE: u32 = 1 << 3;
    pub const BAN: u32 = 1 << 4;
    pub const INVITE: u32 = 1 << 5;
    pub const PIN: u32 = 1 << 6;
    pub const TOPICS: u32 = 1 << 7;
    pub const CALL: u32 = 1 << 8;
    pub const STORIES: u32 = 1 << 9;
    pub const ANONYMOUS: u32 = 1 << 10;
    pub const ADD_ADMINS: u32 = 1 << 11;
    pub const ALL: u32 = (1 << 12) - 1;
}

/// Что разрешено участнику (бит стоит — можно).
pub mod allow {
    pub const TEXT: u32 = 1;
    pub const PHOTO: u32 = 1 << 1;
    pub const VIDEO: u32 = 1 << 2;
    pub const VOICE: u32 = 1 << 3;
    pub const ROUND: u32 = 1 << 4;
    pub const MUSIC: u32 = 1 << 5;
    pub const FILES: u32 = 1 << 6;
    pub const STICKERS: u32 = 1 << 7;
    pub const POLLS: u32 = 1 << 8;
    pub const LINKS: u32 = 1 << 9;
    pub const REACT: u32 = 1 << 10;
    pub const INVITE: u32 = 1 << 11;
    pub const PIN: u32 = 1 << 12;
    pub const INFO: u32 = 1 << 13;
    pub const TOPICS: u32 = 1 << 14;
    pub const ALL: u32 = (1 << 15) - 1;
}

/// Права администратора, которые имеют смысл в чате этого вида.
pub fn admin_items(kind: Kind, forum: bool) -> Vec<(u32, &'static str)> {
    let channel = kind == Kind::Channel;
    let mut list = vec![(admin::CHANGE_INFO, if channel { tr("Изменять профиль канала", "Change channel info") } else { tr("Изменять профиль группы", "Change group info") })];
    if channel {
        list.push((admin::POST, tr("Публиковать сообщения", "Post messages")));
        list.push((admin::EDIT, tr("Изменять чужие сообщения", "Edit messages of others")));
    }
    list.push((admin::DELETE, tr("Удалять сообщения", "Delete messages")));
    list.push((admin::BAN, if channel { tr("Удалять подписчиков", "Remove subscribers") } else { tr("Блокировать участников", "Ban users") }));
    list.push((admin::INVITE, tr("Приглашать и управлять ссылками", "Invite users and manage links")));
    if !channel {
        list.push((admin::PIN, tr("Закреплять сообщения", "Pin messages")));
    }
    if forum {
        list.push((admin::TOPICS, tr("Управлять темами", "Manage topics")));
    }
    list.push((admin::CALL, tr("Управлять эфирами", "Manage live streams")));
    list.push((admin::STORIES, tr("Управлять историями", "Manage stories")));
    if !channel {
        list.push((admin::ANONYMOUS, tr("Оставаться анонимным", "Remain anonymous")));
    }
    list.push((admin::ADD_ADMINS, tr("Назначать администраторов", "Add new admins")));
    list
}

pub fn permission_items(forum: bool) -> Vec<(u32, &'static str)> {
    let mut list = vec![
        (allow::TEXT, tr("Отправлять сообщения", "Send messages")),
        (allow::PHOTO, tr("Фото", "Photos")),
        (allow::VIDEO, tr("Видео", "Videos")),
        (allow::VOICE, tr("Голосовые", "Voice messages")),
        (allow::ROUND, tr("Видеосообщения", "Video messages")),
        (allow::MUSIC, tr("Музыка", "Music")),
        (allow::FILES, tr("Файлы", "Files")),
        (allow::STICKERS, tr("Стикеры и GIF", "Stickers and GIFs")),
        (allow::POLLS, tr("Опросы", "Polls")),
        (allow::LINKS, tr("Предпросмотр ссылок", "Link previews")),
        (allow::REACT, tr("Реакции", "Reactions")),
        (allow::INVITE, tr("Добавлять участников", "Add members")),
        (allow::PIN, tr("Закреплять сообщения", "Pin messages")),
        (allow::INFO, tr("Изменять профиль группы", "Change group info")),
    ];
    if forum {
        list.push((allow::TOPICS, tr("Создавать темы", "Create topics")));
    }
    list
}

pub const SLOW: [i32; 7] = [0, 10, 30, 60, 300, 900, 3600];
/// Срок ссылки в секундах; 0 — без срока.
pub const EXPIRE: [i64; 4] = [0, 3600, 86_400, 604_800];
/// Сколько людей может войти по ссылке; 0 — сколько угодно.
pub const USES: [i32; 4] = [0, 1, 10, 100];

pub fn seconds_label(s: i64) -> String {
    match s {
        0 => tr("нет", "off").to_string(),
        s if s < 60 => tf!("{s} с", "{s}s"),
        s if s < 3600 => tf!("{} мин", "{} min", s / 60),
        s if s < 86_400 => tf!("{} ч", "{} h", s / 3600),
        s => tf!("{} дн", "{} d", s / 86_400),
    }
}

/// Годится ли имя для публичной ссылки (так же проверяет Telegram).
pub fn valid_username(name: &str) -> bool {
    (5..=32).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !name.ends_with('_')
        && !name.contains("__")
}

/// Мои права в этом чате.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mine {
    pub owner: bool,
    /// `None` — не администратор.
    pub admin: Option<u32>,
}

impl Mine {
    pub fn has(&self, right: u32) -> bool {
        self.owner || self.admin.is_some_and(|r| r & right != 0)
    }

    pub fn manages(&self) -> bool {
        self.owner || self.admin.is_some()
    }

    /// Что я могу выдать другому администратору.
    pub fn grantable(&self) -> u32 {
        if self.owner { admin::ALL } else { self.admin.unwrap_or(0) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Section {
    /// Название, описание, фото.
    Profile,
    /// Публичный или частный.
    Type,
    Links,
    Requests,
    Permissions,
    Admins,
    /// Исключения для отдельных участников.
    Exceptions,
    Banned,
    Reactions,
    Topics,
}

/// Какие разделы показывать с моими правами.
pub fn sections(kind: Kind, mine: Mine) -> Vec<Section> {
    use Section::*;
    let channel = kind == Kind::Channel;
    let basic = kind == Kind::Basic;
    if !mine.manages() {
        return Vec::new();
    }
    [
        (Profile, mine.has(admin::CHANGE_INFO)),
        // Обычной группе публичная ссылка недоступна: её сначала делают супергруппой.
        (Type, mine.owner && !basic),
        (Links, mine.has(admin::INVITE)),
        (Requests, mine.has(admin::INVITE)),
        (Permissions, !channel && mine.has(admin::BAN)),
        (Admins, true),
        (Exceptions, !channel && !basic && mine.has(admin::BAN)),
        (Banned, !basic && mine.has(admin::BAN)),
        (Reactions, mine.has(admin::CHANGE_INFO)),
        (Topics, kind == Kind::Supergroup && mine.owner),
    ]
    .into_iter()
    .filter_map(|(s, on)| on.then_some(s))
    .collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Reactions {
    #[default]
    Off,
    All,
    Some(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    pub kind: Kind,
    pub title: String,
    pub about: String,
    /// Пусто — чат частный.
    pub username: String,
    pub mine: Mine,
    /// Что разрешено участникам.
    pub perms: u32,
    pub slow: i32,
    pub reactions: Reactions,
    /// Обычные эмодзи, из которых можно выбирать реакции.
    pub emojis: Vec<String>,
    pub forum: bool,
    /// Сколько заявок на вступление ждут ответа.
    pub requests: i32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Link {
    pub link: String,
    pub title: String,
    /// Unix-время, 0 — без срока.
    pub expire: i64,
    pub limit: i32,
    pub used: i32,
    pub approval: bool,
    pub revoked: bool,
    /// Основная ссылка: после отзыва Telegram выдаёт новую.
    pub permanent: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Admin {
    pub person: Person,
    pub owner: bool,
    pub rights: u32,
    /// Подпись администратора («модератор»).
    pub rank: String,
    pub editable: bool,
    pub is_me: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Restricted {
    pub person: Person,
    pub banned: bool,
    /// Что человеку разрешено (для исключений).
    pub allowed: u32,
}

/// Что меняется в ссылке-приглашении.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkForm {
    pub title: String,
    /// Через сколько секунд перестанет работать; 0 — без срока.
    pub expire_in: i64,
    pub limit: i32,
    pub approval: bool,
}

#[derive(Debug, Clone)]
pub enum Request {
    Load,
    /// `None` — не менять.
    SetInfo { title: Option<String>, about: Option<String> },
    SetPhoto(PathBuf),
    /// Пустая строка делает чат частным.
    SetUsername(String),
    Links,
    CreateLink(LinkForm),
    EditLink { link: String, form: LinkForm },
    RevokeLink(String),
    /// Удалить уже отозванную.
    DeleteLink(String),
    JoinRequests,
    AnswerJoin { user: i64, approve: bool },
    SetPermissions { perms: u32, slow: i32 },
    Admins,
    /// `rights: None` снимает администратора.
    SetAdmin { user: i64, rights: Option<u32>, rank: String },
    /// Исключения и чёрный список.
    Restrictions,
    /// `allowed: allow::ALL` убирает исключение.
    Restrict { user: i64, allowed: u32 },
    Ban { user: i64 },
    Unban { user: i64 },
    SetReactions(Reactions),
    SetTopics(bool),
    /// Обычную группу сделать супергруппой. Назад дороги нет.
    Upgrade,
    /// Удалить группу или канал у всех. Только владелец.
    Delete,
}

impl Request {
    /// Меняет ли то, что видно в списке чатов.
    pub fn changes_list(&self) -> bool {
        matches!(self, Self::SetInfo { title: Some(_), .. } | Self::SetPhoto(_) | Self::SetUsername(_) | Self::SetTopics(_))
    }

    /// Только читает: экран после него не закрывается.
    pub fn reads(&self) -> bool {
        matches!(self, Self::Load | Self::Links | Self::JoinRequests | Self::Admins | Self::Restrictions)
    }
}

#[derive(Debug)]
pub enum Reply {
    Info(Info),
    Links(Vec<Link>),
    JoinRequests(Vec<(Person, String)>),
    /// `others` — участники, которых можно назначить.
    Admins { admins: Vec<Admin>, others: Vec<Person> },
    Restrictions { list: Vec<Restricted>, others: Vec<Person> },
    /// Изменение принято.
    Done,
    /// Группа стала супергруппой: это уже другой чат.
    Upgraded(crate::model::Chat),
    Deleted,
    Failed(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_follow_the_rights() {
        use Section::*;
        let owner = Mine { owner: true, admin: None };
        assert!(sections(Kind::Supergroup, Mine::default()).is_empty());
        assert!(sections(Kind::Supergroup, owner).contains(&Topics));
        let channel = sections(Kind::Channel, owner);
        assert!(!channel.contains(&Permissions) && !channel.contains(&Exceptions) && channel.contains(&Banned));
        let basic = sections(Kind::Basic, owner);
        assert!(!basic.contains(&Type) && !basic.contains(&Banned) && basic.contains(&Permissions));
        // Администратор без прав видит только список администраторов.
        assert_eq!(sections(Kind::Supergroup, Mine { owner: false, admin: Some(0) }), vec![Admins]);
        let inviter = sections(Kind::Supergroup, Mine { owner: false, admin: Some(admin::INVITE) });
        assert_eq!(inviter, vec![Links, Requests, Admins]);
    }

    #[test]
    fn nobody_grants_more_than_they_have() {
        let me = Mine { owner: false, admin: Some(admin::BAN | admin::ADD_ADMINS) };
        assert_eq!(me.grantable() & admin::DELETE, 0);
        assert_eq!(Mine { owner: true, admin: None }.grantable(), admin::ALL);
    }

    #[test]
    fn usernames() {
        assert!(valid_username("ciel_dev"));
        for bad in ["ab", "1ciel", "ciel_", "ci__el", "ciel dev", "чатик"] {
            assert!(!valid_username(bad), "{bad}");
        }
    }
}
