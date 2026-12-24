//! Счётчики на папках и на значке в трее: чистые правила.

use std::collections::HashSet;

use crate::model::{Chat, Folder};

/// Чат просит внимания: есть непрочитанное со звуком или меня упомянули.
fn loud(c: &Chat, mentions: &HashSet<i64>) -> bool {
    !c.archived && (mentions.contains(&c.id) || (!c.muted && (c.unread > 0 || c.unread_mark)))
}

/// Число на значке в трее.
pub fn total(chats: &[Chat], mentions: &HashSet<i64>) -> usize {
    chats.iter().filter(|c| loud(c, mentions)).count()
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

/// Цифры 3×5, по строке на тройку бит сверху вниз.
const DIGITS: [u16; 10] = [
    0b111_101_101_101_111, 0b010_110_010_010_111, 0b111_001_111_100_111, 0b111_001_111_001_111, 0b101_101_111_001_001,
    0b111_100_111_001_111, 0b111_100_111_101_111, 0b111_001_001_001_001, 0b111_101_111_101_111, 0b111_101_111_001_111,
];
const PLUS: u16 = 0b000_010_111_010_000;

/// Красный кружок с числом в правом нижнем углу значка. `pixels` — BGRA, `side`×`side`, сверху вниз.
pub fn paint(pixels: &mut [u8], side: usize, count: usize) {
    if count == 0 || side < 16 || pixels.len() < side * side * 4 {
        return;
    }
    let r = side as f32 * 0.36;
    let centre = side as f32 - r;
    for y in 0..side {
        for x in 0..side {
            let (dx, dy) = (x as f32 + 0.5 - centre, y as f32 + 0.5 - centre);
            if dx * dx + dy * dy <= r * r {
                pixels[(y * side + x) * 4..][..4].copy_from_slice(&[0x30, 0x30, 0xe0, 0xff]);
            }
        }
    }
    let glyphs: Vec<u16> = if count > 9 { vec![DIGITS[9], PLUS] } else { vec![DIGITS[count]] };
    let scale = (side / 12).max(1);
    let width = glyphs.len() * 4 * scale - scale;
    let left = (centre as usize).saturating_sub(width / 2);
    let top = (centre as usize).saturating_sub(5 * scale / 2);
    for (i, glyph) in glyphs.iter().enumerate() {
        for row in 0..5 {
            for col in 0..3 {
                if glyph >> (14 - row * 3 - col) & 1 == 0 {
                    continue;
                }
                for y in 0..scale {
                    for x in 0..scale {
                        let (px, py) = (left + (i * 4 + col) * scale + x, top + row * scale + y);
                        if px < side && py < side {
                            pixels[(py * side + px) * 4..][..4].copy_from_slice(&[0xff; 4]);
                        }
                    }
                }
            }
        }
    }
}

/// Число на строке архива: в скольких чатах там есть непрочитанное.
pub fn archive(chats: &[Chat]) -> usize {
    chats.iter().filter(|c| c.archived && (c.unread > 0 || c.unread_mark)).count()
}

#[cfg(test)]
mod tests {
    use super::{folder, paint, total};
    use crate::model::{Chat, ChatKind, Folder};
    use std::collections::HashSet;

    fn chat(id: i64, unread: i32, muted: bool) -> Chat {
        Chat { id, name: String::new(), last_text: String::new(), last_date: 0, unread, kind: ChatKind::Group, read_outbox: 0, username: String::new(), pinned: false, muted, archived: false, unread_mark: false, forum: false, top: 0 }
    }

    #[test]
    fn counts() {
        let chats = [chat(1, 5, false), chat(2, 1, true), chat(3, 0, false)];
        let none = HashSet::new();
        assert_eq!(total(&chats, &none), 1);
        // Упоминание слышно и в чате без звука.
        assert_eq!(total(&chats, &HashSet::from([2])), 2);
        assert_eq!(folder(&chats, None, &none), Some((1, false)));
        assert_eq!(folder(&chats[1..], None, &none), Some((1, true)));
        assert_eq!(folder(&chats[2..], None, &none), None);
        let only = Folder { include: vec![3], ..Default::default() };
        assert_eq!(folder(&chats, Some(&only), &none), None);
    }

    #[test]
    fn badge_pixels() {
        let mut p = vec![0u8; 32 * 32 * 4];
        paint(&mut p, 32, 0);
        assert!(p.iter().all(|b| *b == 0));
        paint(&mut p, 32, 12);
        let white = p.chunks(4).filter(|c| *c == [0xff; 4]).count();
        assert!(white > 20, "{white}");
        // Левый верхний угол значка остаётся как был.
        assert_eq!(&p[..4], &[0; 4]);
    }
}
