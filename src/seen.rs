//! Когда собеседник был в сети: ровно с той точностью, с какой это отдаёт Telegram.

use crate::model::{fmt_date_with, fmt_time_with};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seen {
    /// В сети до этого времени.
    Online { until: i64 },
    At(i64),
    /// Точное время скрыто: Telegram говорит только «недавно» и подобное.
    Recently,
    LastWeek,
    LastMonth,
    LongAgo,
}

/// «минуту», «2 минуты», «5 минут».
fn plural(n: i64, one: &str, few: &str, many: &str) -> String {
    let word = match (n % 10, n % 100) {
        (1, h) if h != 11 => one,
        (2..=4, h) if !(12..=14).contains(&h) => few,
        _ => many,
    };
    format!("{n} {word}")
}

/// Подпись под именем. `offset` — смещение местного времени.
pub fn label(seen: Seen, now: i64, offset: i64) -> String {
    let at = match seen {
        Seen::Online { until } if until > now => return crate::lang::tr("в сети", "online").into(),
        // Срок вышел, а новое состояние не пришло.
        Seen::Online { until } => until,
        Seen::At(at) => at,
        Seen::Recently => return crate::lang::tr("был(а) недавно", "last seen recently").into(),
        Seen::LastWeek => return crate::lang::tr("был(а) на этой неделе", "last seen within a week").into(),
        Seen::LastMonth => return crate::lang::tr("был(а) в этом месяце", "last seen within a month").into(),
        Seen::LongAgo => return crate::lang::tr("был(а) давно", "last seen a long time ago").into(),
    };
    let en = crate::settings::english();
    let ago = (now - at).max(0);
    let day = |t: i64| (t + offset).div_euclid(86400);
    if ago < 60 {
        crate::lang::tr("был(а) только что", "last seen just now").into()
    } else if ago < 3600 {
        let n = ago / 60;
        if en {
            format!("last seen {n} min ago")
        } else {
            format!("был(а) {} назад", plural(n, "минуту", "минуты", "минут"))
        }
    } else if day(at) == day(now) {
        let n = ago / 3600;
        if en {
            format!("last seen {n} h ago")
        } else {
            format!("был(а) {} назад", plural(n, "час", "часа", "часов"))
        }
    } else if day(at) == day(now) - 1 {
        let time = fmt_time_with(at, offset);
        if en { format!("last seen yesterday at {time}") } else { format!("был(а) вчера в {time}") }
    } else {
        let date = fmt_date_with(at, offset);
        if en { format!("last seen {date}") } else { format!("был(а) {date}") }
    }
}

#[cfg(test)]
mod tests {
    use super::{Seen, label};

    #[test]
    fn exactness_follows_telegram() {
        // 2026-09-21 14:13:20 UTC.
        let now = 1_790_000_000;
        let at = |ago: i64| label(Seen::At(now - ago), now, 0);
        assert_eq!(at(5), "был(а) только что");
        assert_eq!(at(60), "был(а) 1 минуту назад");
        assert_eq!(at(5 * 60), "был(а) 5 минут назад");
        assert_eq!(at(22 * 60), "был(а) 22 минуты назад");
        assert_eq!(at(3 * 3600), "был(а) 3 часа назад");
        assert_eq!(at(86400), "был(а) вчера в 14:13");
        assert!(at(10 * 86400).starts_with("был(а) 11.09."));
        assert_eq!(label(Seen::Online { until: now + 10 }, now, 0), "в сети");
        assert_eq!(label(Seen::Online { until: now - 300 }, now, 0), "был(а) 5 минут назад");
        assert_eq!(label(Seen::Recently, now, 0), "был(а) недавно");
    }
}
