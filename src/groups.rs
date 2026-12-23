//! Группы и каналы: что окно просит, что получает в ответ и кому какие действия доступны.

use std::path::PathBuf;

use crate::model::Chat;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Обычная группа (`messages.createChat`).
    Basic,
    Supergroup,
    Channel,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rank {
    Owner,
    Admin,
    Member,
}

/// Права администратора, от которых зависит, что показывать.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rights {
    pub ban: bool,
    pub invite: bool,
    pub add_admins: bool,
}

/// Кто я в этом чате.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Me {
    pub owner: bool,
    pub admin: Option<Rights>,
    /// Обычным участникам разрешено приглашать.
    pub members_may_invite: bool,
}

/// Участник, над которым что-то делают.
#[derive(Clone, Copy, Debug)]
pub struct Target {
    pub is_me: bool,
    pub rank: Rank,
    /// Этого администратора назначил я или мне разрешено его менять.
    pub editable: bool,
    pub invited_by_me: bool,
}

impl Me {
    pub fn can_add(&self, kind: Kind) -> bool {
        self.owner || self.admin.is_some_and(|r| r.invite) || (kind != Kind::Channel && self.members_may_invite)
    }

    pub fn can_remove(&self, kind: Kind, t: Target) -> bool {
        if t.is_me || t.rank == Rank::Owner {
            return false;
        }
        let ban = self.admin.is_some_and(|r| r.ban);
        self.owner
            || match kind {
                Kind::Basic => t.rank == Rank::Member && (ban || t.invited_by_me),
                _ => ban && (t.rank == Rank::Member || t.editable),
            }
    }

    pub fn can_change_admin(&self, kind: Kind, t: Target) -> bool {
        if t.is_me || t.rank == Rank::Owner {
            return false;
        }
        self.owner
            // В обычной группе администраторов назначает только владелец.
            || (kind != Kind::Basic
                && self.admin.is_some_and(|r| r.add_admins)
                && (t.rank == Rank::Member || t.editable))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    pub id: i64,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub person: Person,
    pub rank: Rank,
    pub is_me: bool,
    pub can_remove: bool,
    pub can_change_admin: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Members {
    pub kind: Kind,
    pub list: Vec<Member>,
    /// Сколько участников всего: в `list` может быть только начало.
    pub total: i32,
    pub can_add: bool,
    pub can_leave: bool,
    pub owner: bool,
}

#[derive(Debug, Clone)]
pub enum Request {
    Contacts,
    Create { channel: bool, title: String, photo: Option<PathBuf>, members: Vec<i64> },
    Members { chat: i64 },
    Add { chat: i64, users: Vec<i64> },
    Remove { chat: i64, user: i64 },
    Admin { chat: i64, user: i64, on: bool },
    Leave { chat: i64 },
    /// Открыть переписку с контактом, которого нет в списке чатов.
    Open { user: i64, name: String },
}

#[derive(Debug)]
pub enum Reply {
    Contacts(Vec<Person>),
    /// Группа или канал созданы; `note` — что при этом не получилось.
    Created { chat: Chat, note: Option<String> },
    Members { chat: i64, members: Members, note: Option<String> },
    Left { chat: i64 },
    Opened { chat: Chat },
    /// `chat` — чей это был запрос; `None` — создание или контакты.
    Failed { chat: Option<i64>, error: String },
}

#[cfg(test)]
mod tests {
    use super::{Kind, Me, Rank, Rights, Target};

    fn target(rank: Rank) -> Target {
        Target { is_me: false, rank, editable: false, invited_by_me: false }
    }

    #[test]
    fn nobody_touches_the_owner_or_themselves() {
        let owner = Me { owner: true, ..Default::default() };
        for kind in [Kind::Basic, Kind::Supergroup, Kind::Channel] {
            assert!(!owner.can_remove(kind, target(Rank::Owner)));
            assert!(!owner.can_change_admin(kind, Target { is_me: true, ..target(Rank::Member) }));
            assert!(owner.can_remove(kind, target(Rank::Admin)) && owner.can_change_admin(kind, target(Rank::Admin)));
        }
    }

    #[test]
    fn a_plain_member_gets_no_actions() {
        let me = Me::default();
        for kind in [Kind::Basic, Kind::Supergroup, Kind::Channel] {
            assert!(!me.can_add(kind));
            assert!(!me.can_remove(kind, target(Rank::Member)) && !me.can_change_admin(kind, target(Rank::Member)));
        }
        let me = Me { members_may_invite: true, ..me };
        assert!(me.can_add(Kind::Supergroup) && !me.can_add(Kind::Channel));
        assert!(me.can_remove(Kind::Basic, Target { invited_by_me: true, ..target(Rank::Member) }));
    }

    #[test]
    fn an_admin_is_limited_by_their_rights() {
        let me = Me { admin: Some(Rights { ban: true, ..Default::default() }), ..Default::default() };
        assert!(me.can_remove(Kind::Supergroup, target(Rank::Member)));
        assert!(!me.can_remove(Kind::Supergroup, target(Rank::Admin)));
        assert!(me.can_remove(Kind::Supergroup, Target { editable: true, ..target(Rank::Admin) }));
        assert!(!me.can_remove(Kind::Basic, target(Rank::Admin)));
        assert!(!me.can_change_admin(Kind::Supergroup, target(Rank::Member)));
        let me = Me { admin: Some(Rights { add_admins: true, ..Default::default() }), ..Default::default() };
        assert!(me.can_change_admin(Kind::Channel, target(Rank::Member)));
        assert!(!me.can_change_admin(Kind::Basic, target(Rank::Member)));
        assert!(!me.can_remove(Kind::Channel, target(Rank::Member)));
    }
}
