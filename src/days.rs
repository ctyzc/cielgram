//! Даты в переписке и в списке чатов, и подписи авторов в группах: чистые правила.

use crate::model::{Msg, fmt_date_with, fmt_time_with};

fn day(unix: i64, offset: i64) -> i64 {
    (unix + offset).div_euclid(86400)
}

/// Год, месяц (1–12) и число по номеру дня от 1970 года.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Начинается ли с этого сообщения новый день.
pub fn starts_day(before: Option<&Msg>, m: &Msg, offset: i64) -> bool {
    before.is_none_or(|p| day(p.date, offset) != day(m.date, offset))
}

/// Подпись между днями: «Сегодня», «Вчера», «12 декабря», «12 декабря 2025».
pub fn separator(date: i64, now: i64, offset: i64, english: bool) -> String {
    let (then, today) = (day(date, offset), day(now, offset));
    if then == today {
        return if english { "Today" } else { "Сегодня" }.to_string();
    }
    if then == today - 1 {
        return if english { "Yesterday" } else { "Вчера" }.to_string();
    }
    let (y, m, d) = civil(then);
    let names = if english {
        ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"]
    } else {
        ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"]
    };
    let month = names[(m - 1) as usize];
    let text = if english { format!("{month} {d}") } else { format!("{d} {month}") };
    match (y == civil(today).0, english) {
        (true, _) => text,
        (false, true) => format!("{text}, {y}"),
        (false, false) => format!("{text} {y}"),
    }
}

/// Время в строке списка чатов: сегодня часы, за неделю день недели, дальше число.
pub fn in_list(date: i64, now: i64, offset: i64, english: bool) -> String {
    if date == 0 {
        return String::new();
    }
    let (then, today) = (day(date, offset), day(now, offset));
    match today - then {
        // Часы отправителя могли спешить: «будущее» показываем временем.
        ..=0 => fmt_time_with(date, offset),
        1..=6 => {
            // 1 января 1970 года — четверг.
            let names = if english { ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"] } else { ["пн", "вт", "ср", "чт", "пт", "сб", "вс"] };
            names[(then + 3).rem_euclid(7) as usize].to_string()
        }
        _ => {
            let full = fmt_date_with(date, offset);
            // «12.03.25»: век в узкой строке лишний.
            format!("{}{}", &full[..6], &full[full.len() - 2..])
        }
    }
}

/// Нужно ли имя над сообщением в группе: на первом из подряд идущих сообщений одного автора.
pub fn shows_author(before: Option<&Msg>, m: &Msg, offset: i64) -> bool {
    if m.outgoing || m.service.is_some() || m.sender.is_empty() {
        return false;
    }
    before.is_none_or(|p| p.outgoing || p.service.is_some() || p.sender != m.sender || starts_day(Some(p), m, offset))
}

/// Последнее из идущих подряд сообщений автора: у него стоит фото.
pub fn ends_run(m: &Msg, after: Option<&Msg>, offset: i64) -> bool {
    after.is_none_or(|next| next.outgoing || next.service.is_some() || shows_author(Some(m), next, offset))
}

/// «950», «1,2K», «15K», «3,4M» — просмотры поста.
pub fn short_count(n: i32) -> String {
    let n = n.max(0);
    let (value, unit) = match n {
        0..1000 => return n.to_string(),
        1000..1_000_000 => (f64::from(n) / 1000., "K"),
        _ => (f64::from(n) / 1_000_000., "M"),
    };
    // Десятые отбрасываем, а не округляем: «999,9K» не станет «1000K».
    if value < 10. && (value * 10.).floor() % 10. != 0. {
        format!("{:.1}{unit}", (value * 10.).floor() / 10.).replace('.', ",")
    } else {
        format!("{}{unit}", value.floor())
    }
}

/// Число для цвета имени: у одного человека он всегда один.
pub fn name_seed(name: &str) -> i64 {
    name.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b))).into()
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::{in_list, separator, shows_author, starts_day};
    use crate::model::Msg;

    // 14.11.2023 22:13:20 по Гринвичу, вторник.
    const T: i64 = 1_700_000_000;
    const DAY: i64 = 86_400;

    #[test]
    fn separators() {
        assert_eq!(separator(T, T, 0, false), "Сегодня");
        assert_eq!(separator(T - DAY, T, 0, false), "Вчера");
        assert_eq!(separator(T - 10 * DAY, T, 0, false), "4 ноября");
        assert_eq!(separator(T - 400 * DAY, T, 0, false), "10 октября 2022");
        assert_eq!(separator(T - 10 * DAY, T, 0, true), "November 4");
        // Полночь считается по местному времени.
        assert_eq!(separator(T, T + 3 * 3600, 0, false), "Вчера");
        assert_eq!(separator(T, T + 3 * 3600, 3 * 3600, false), "Сегодня");
    }

    #[test]
    fn list_times() {
        assert_eq!(in_list(T, T, 0, false), "22:13");
        assert_eq!(in_list(T - DAY, T, 0, false), "пн");
        assert_eq!(in_list(T - 6 * DAY, T, 0, false), "ср");
        assert_eq!(in_list(T - 7 * DAY, T, 0, false), "07.11.23");
        assert_eq!(in_list(0, T, 0, false), "");
    }

    #[test]
    fn days_and_authors() {
        let msg = |sender: &str, date: i64| Msg { sender: sender.into(), date, ..Msg::blank(1) };
        let a = msg("Анна", T);
        assert!(starts_day(None, &a, 0));
        assert!(!starts_day(Some(&a), &msg("Анна", T + 60), 0));
        assert!(starts_day(Some(&a), &msg("Анна", T + 3 * 3600), 0));
        assert!(shows_author(None, &a, 0));
        assert!(!shows_author(Some(&a), &msg("Анна", T + 60), 0));
        assert!(shows_author(Some(&a), &msg("Саша", T + 60), 0));
        assert!(shows_author(Some(&a), &msg("Анна", T + DAY), 0));
        let mine = Msg { outgoing: true, ..msg("Я", T) };
        assert!(!shows_author(None, &mine, 0));
        assert!(shows_author(Some(&mine), &a, 0));
        assert!(!shows_author(None, &msg("", T), 0));
        assert!(!super::ends_run(&a, Some(&msg("Анна", T + 60)), 0));
        assert!(super::ends_run(&a, Some(&msg("Саша", T + 60)), 0));
        assert!(super::ends_run(&a, Some(&mine), 0));
        assert!(super::ends_run(&a, None, 0));
        let counts = [950, 1000, 1250, 15_900, 999_999, 3_400_000].map(super::short_count);
        assert_eq!(counts, ["950", "1K", "1,2K", "15K", "999K", "3,4M"]);
    }
}
