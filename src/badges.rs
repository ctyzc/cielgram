//! Счётчики на папках и на значке в трее: чистые правила.

use std::collections::HashSet;

use crate::model::{Chat, Folder};

/// Чат просит внимания: есть непрочитанное со звуком или меня упомянули.
fn loud(c: &Chat, mentions: &HashSet<i64>) -> bool {
    !c.archived && (mentions.contains(&c.id) || (!c.muted && (c.unread > 0 || c.unread_mark)))
}

/// Число на значке программы: непрочитанные сообщения. Чат без звука с упоминанием
/// и чат, помеченный непрочитанным, считаются за одно.
pub fn total(chats: &[Chat], mentions: &HashSet<i64>) -> usize {
    chats.iter().filter(|c| loud(c, mentions)).map(|c| if c.muted { 1 } else { c.unread.max(1) as usize }).sum()
}

/// Число у названия папки (`None` — «Все чаты») и признак, что всё это без звука. Ноль не пишется.
pub fn folder(chats: &[Chat], folder: Option<&Folder>, mentions: &HashSet<i64>) -> Option<(usize, bool)> {
    let inside = || chats.iter().filter(|c| folder.map_or(!c.archived, |f| f.contains(c)));
    let count = inside().filter(|c| loud(c, mentions)).count();
    if count > 0 {
        return Some((count, false));
    }
    let quiet = inside().filter(|c| c.unread > 0 || c.unread_mark).count();
    (quiet > 0).then_some((quiet, true))
}

/// Число на строке архива: в скольких чатах там есть непрочитанное.
pub fn archive(chats: &[Chat]) -> usize {
    chats.iter().filter(|c| c.archived && (c.unread > 0 || c.unread_mark)).count()
}

#[cfg(test)]
mod tests {
    use super::{folder, total};
    use crate::model::{Chat, ChatKind, Folder};
    use std::collections::HashSet;

    fn chat(id: i64, unread: i32, muted: bool) -> Chat {
        Chat { id, name: String::new(), last_text: String::new(), last_date: 0, unread, kind: ChatKind::Group, last_out: false, read_outbox: 0, username: String::new(), pinned: false, muted, archived: false, unread_mark: false, forum: false, top: 0 }
    }

    #[test]
    fn counts() {
        let chats = [chat(1, 5, false), chat(2, 1, true), chat(3, 0, false)];
        let none = HashSet::new();
        assert_eq!(total(&chats, &none), 5);
        // Упоминание слышно и в чате без звука.
        assert_eq!(total(&chats, &HashSet::from([2])), 6);
        assert_eq!(folder(&chats, None, &none), Some((1, false)));
        assert_eq!(folder(&chats[1..], None, &none), Some((1, true)));
        assert_eq!(folder(&chats[2..], None, &none), None);
        let only = Folder { include: vec![3], ..Default::default() };
        assert_eq!(folder(&chats, Some(&only), &none), None);
    }
}
