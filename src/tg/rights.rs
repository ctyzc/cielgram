//! Где писать нельзя: каналы без права публиковать и группы с запретом на сообщения.

use grammers_client::tl;

/// Мои права в группе или канале, всё, от чего зависит поле ввода.
#[derive(Clone, Copy, Default)]
struct Rights {
    broadcast: bool,
    creator: bool,
    /// `Some` — я администратор; внутри — могу ли публиковать в канале.
    admin_posts: Option<bool>,
    banned: bool,
    everyone_banned: bool,
    gone: bool,
}

fn allowed(r: Rights) -> bool {
    if r.gone {
        false
    } else if r.creator {
        true
    } else if let Some(posts) = r.admin_posts {
        !r.broadcast || posts
    } else {
        !r.broadcast && !r.banned && !r.everyone_banned
    }
}

fn mutes(rights: &Option<tl::enums::ChatBannedRights>) -> bool {
    matches!(rights, Some(tl::enums::ChatBannedRights::Rights(r)) if r.send_messages)
}

/// Можно ли писать. Личные переписки сюда не приходят.
pub(super) fn can_write(chat: &tl::enums::Chat) -> bool {
    use tl::enums::Chat as C;
    let posts = |a: &tl::enums::ChatAdminRights| {
        let tl::enums::ChatAdminRights::Rights(a) = a;
        a.post_messages
    };
    allowed(match chat {
        C::Channel(c) => Rights {
            broadcast: c.broadcast,
            creator: c.creator,
            admin_posts: c.admin_rights.as_ref().map(posts),
            banned: mutes(&c.banned_rights),
            everyone_banned: mutes(&c.default_banned_rights),
            gone: false,
        },
        C::Chat(c) => Rights {
            creator: c.creator,
            admin_posts: c.admin_rights.as_ref().map(posts),
            everyone_banned: mutes(&c.default_banned_rights),
            gone: c.deactivated || c.left,
            ..Default::default()
        },
        C::ChannelForbidden(_) | C::Forbidden(_) => Rights { gone: true, ..Default::default() },
        _ => Rights::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::{Rights, allowed};

    #[test]
    fn who_may_write() {
        let channel = Rights { broadcast: true, ..Default::default() };
        let group = Rights::default();
        assert!(!allowed(channel));
        assert!(allowed(group));
        assert!(allowed(Rights { creator: true, ..channel }));
        assert!(allowed(Rights { admin_posts: Some(true), ..channel }));
        assert!(!allowed(Rights { admin_posts: Some(false), ..channel }));
        assert!(!allowed(Rights { everyone_banned: true, ..group }));
        assert!(!allowed(Rights { banned: true, ..group }));
        // Администратору общий запрет не помеха.
        assert!(allowed(Rights { everyone_banned: true, admin_posts: Some(false), ..group }));
        assert!(!allowed(Rights { gone: true, creator: true, ..group }));
    }
}
