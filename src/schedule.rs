//! Отправка без звука и по расписанию: что просим у Telegram и счёт местного времени.

use crate::lang::tr;
use std::path::PathBuf;

/// Ближе этого к «сейчас» не назначаем: Telegram отправил бы сразу.
pub const MIN_AHEAD: i64 = 60;
/// Запас по часам сервера прямо перед отправкой (пока грузились файлы, время могло подойти).
pub const SERVER_MARGIN: i64 = 30;
/// Дальше года Telegram не принимает.
pub const MAX_AHEAD: i64 = 365 * 86400;

/// Как отправить.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct How {
    pub silent: bool,
    /// Когда отправить (Unix); `None` — сразу.
    pub at: Option<i64>,
}

#[derive(Debug)]
pub enum Request {
    Text { chat: i64, text: String, reply_to: Option<i32>, how: How },
    /// `topic` — первое сообщение темы форума: туда идут части после первой.
    Files { chat: i64, paths: Vec<PathBuf>, caption: String, reply_to: Option<i32>, topic: Option<i32>, how: How },
    List { chat: i64 },
    /// Новый текст запланированного; время обязательно прежнее, иначе Telegram правил бы обычное сообщение.
    Edit { chat: i64, id: i32, text: String, at: i64 },
    Move { chat: i64, ids: Vec<i32>, at: i64 },
    SendNow { chat: i64, ids: Vec<i32> },
    Delete { chat: i64, ids: Vec<i32> },
}

/// Запланированное сообщение, как его отдал Telegram.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: i32,
    pub date: i64,
    pub text: String,
    /// Что приложено («Фото», имя файла); `None` — только текст.
    pub media: Option<String>,
    pub silent: bool,
    pub group: Option<i64>,
}

#[derive(Debug)]
pub enum Reply {
    /// `own` — это «Избранное»: там не отправка, а напоминание.
    List { chat: i64, items: Vec<Item>, own: bool },
    /// Список мог измениться: перечитать.
    Changed { chat: i64 },
    /// Сообщения ушли в чат мимо обычного ответа: перечитать переписку.
    Delivered { chat: i64 },
    /// Не ушло: вернуть набранное и файлы.
    Failed { chat: i64, text: String, reply_to: Option<i32>, paths: Vec<PathBuf>, error: String },
    /// Не вышло действие со списком.
    ActionFailed { chat: i64, error: String },
}

/// Альбом в списке — одна строка.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub ids: Vec<i32>,
    pub date: i64,
    /// Сообщение с подписью (его и правим) и сама подпись.
    pub text_id: i32,
    pub text: String,
    pub media: Option<String>,
    pub silent: bool,
}

/// По времени отправки; части одного альбома вместе.
pub fn entries(mut items: Vec<Item>) -> Vec<Entry> {
    items.sort_by_key(|i| (i.date, i.id));
    let mut out: Vec<(Option<i64>, Entry)> = Vec::new();
    for item in items {
        if let Some(group) = item.group
            && let Some((_, e)) = out.iter_mut().find(|(g, _)| *g == Some(group))
        {
            e.ids.push(item.id);
            if e.text.is_empty() && !item.text.is_empty() {
                (e.text_id, e.text) = (item.id, item.text);
            }
            continue;
        }
        let entry = Entry { ids: vec![item.id], date: item.date, text_id: item.id, text: item.text, media: item.media, silent: item.silent };
        out.push((item.group, entry));
    }
    out.into_iter().map(|(_, e)| e).collect()
}

/// Годится ли время.
pub fn check(at: i64, now: i64) -> Result<(), &'static str> {
    if at < now + MIN_AHEAD {
        Err(tr("Это время уже прошло или слишком близко. Выберите позже.", "That time has passed or is too close. Pick a later one."))
    } else if at > now + MAX_AHEAD {
        Err(tr("Не дальше чем на год вперёд.", "No more than a year ahead."))
    } else {
        Ok(())
    }
}

/// Отказ Telegram словами.
pub fn explain(error: &str) -> String {
    let known = [
        ("SCHEDULE_DATE_TOO_LATE", tr("Слишком далёкая дата.", "The date is too far away.")),
        ("SCHEDULE_TOO_MUCH", tr("В этом чате уже слишком много запланированных сообщений.", "Too many scheduled messages in this chat.")),
        ("SCHEDULE_STATUS_PRIVATE", tr("Нельзя запланировать: время в сети скрыто.", "Cannot schedule: the last seen time is hidden.")),
        ("SCHEDULE_BOT_NOT_ALLOWED", tr("Ботам отправлять по расписанию нельзя.", "Bots cannot schedule messages.")),
        ("MESSAGE_ID_INVALID", tr("Этого сообщения в запланированных уже нет.", "This message is no longer scheduled.")),
        ("SLOWMODE_WAIT", tr("В этом чате включён медленный режим.", "Slow mode is on in this chat.")),
        ("CHAT_WRITE_FORBIDDEN", tr("Писать в этот чат нельзя.", "You cannot write to this chat.")),
    ];
    match known.iter().find(|(code, _)| error.contains(code)) {
        Some((_, words)) => words.to_string(),
        None if error.contains("request error") && !error.contains("rpc error") => {
            tr("Нет связи с Telegram.", "No connection to Telegram.").to_string()
        }
        None => error.to_string(),
    }
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Дата и время по календарю.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
}

/// Дней от 1970-01-01.
pub fn day_number(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = i64::from((month + 9) % 12);
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Календарная дата по числу дней от 1970-01-01.
pub fn date_of(days: i64) -> (i32, u32, u32) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
    (year, month, day)
}

/// 0 — понедельник.
pub fn weekday(days: i64) -> u32 {
    (days + 3).rem_euclid(7) as u32
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    let next = if month == 12 { day_number(year + 1, 1, 1) } else { day_number(year, month + 1, 1) };
    (next - day_number(year, month, 1)) as u32
}

fn plain_unix(s: Stamp) -> i64 {
    day_number(s.year, s.month, s.day) * 86400 + i64::from(s.hour) * 3600 + i64::from(s.minute) * 60
}

fn plain_stamp(unix: i64) -> Stamp {
    let (year, month, day) = date_of(unix.div_euclid(86400));
    let secs = unix.rem_euclid(86400);
    Stamp { year, month, day, hour: (secs / 3600) as u32, minute: (secs / 60 % 60) as u32 }
}

/// Перевод между UTC и местным временем по правилам Windows: летнее время берётся на ту дату, а не на сегодня.
fn shift(s: Stamp, to_local: bool) -> Option<Stamp> {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::Time::{SystemTimeToTzSpecificLocalTime, TzSpecificLocalTimeToSystemTime};
    let from = SYSTEMTIME {
        wYear: s.year as u16,
        wMonth: s.month as u16,
        wDayOfWeek: 0,
        wDay: s.day as u16,
        wHour: s.hour as u16,
        wMinute: s.minute as u16,
        wSecond: 0,
        wMilliseconds: 0,
    };
    let mut to: SYSTEMTIME = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        if to_local {
            SystemTimeToTzSpecificLocalTime(std::ptr::null(), &from, &mut to)
        } else {
            TzSpecificLocalTimeToSystemTime(std::ptr::null(), &from, &mut to)
        }
    };
    (ok != 0).then(|| Stamp {
        year: i32::from(to.wYear),
        month: u32::from(to.wMonth),
        day: u32::from(to.wDay),
        hour: u32::from(to.wHour),
        minute: u32::from(to.wMinute),
    })
}

/// Местное время момента.
pub fn local(unix: i64) -> Stamp {
    let utc = plain_stamp(unix);
    shift(utc, true).unwrap_or(utc)
}

/// Момент по местному времени.
pub fn unix_of(s: Stamp) -> Option<i64> {
    shift(s, false).map(plain_unix)
}

pub fn month_name(month: u32) -> &'static str {
    let names = [
        tr("Январь", "January"),
        tr("Февраль", "February"),
        tr("Март", "March"),
        tr("Апрель", "April"),
        tr("Май", "May"),
        tr("Июнь", "June"),
        tr("Июль", "July"),
        tr("Август", "August"),
        tr("Сентябрь", "September"),
        tr("Октябрь", "October"),
        tr("Ноябрь", "November"),
        tr("Декабрь", "December"),
    ];
    names[(month.clamp(1, 12) - 1) as usize]
}

fn month_of(month: u32) -> &'static str {
    let names = [
        tr("января", "January"),
        tr("февраля", "February"),
        tr("марта", "March"),
        tr("апреля", "April"),
        tr("мая", "May"),
        tr("июня", "June"),
        tr("июля", "July"),
        tr("августа", "August"),
        tr("сентября", "September"),
        tr("октября", "October"),
        tr("ноября", "November"),
        tr("декабря", "December"),
    ];
    names[(month.clamp(1, 12) - 1) as usize]
}

/// «сегодня в 14:00», «завтра в 09:00», «26 декабря в 10:30».
pub fn when(at: Stamp, today: Stamp) -> String {
    let time = format!("{:02}:{:02}", at.hour, at.minute);
    let ahead = day_number(at.year, at.month, at.day) - day_number(today.year, today.month, today.day);
    let day = match ahead {
        0 => tr("сегодня", "today").to_string(),
        1 => tr("завтра", "tomorrow").to_string(),
        _ if at.year == today.year => format!("{} {}", at.day, month_of(at.month)),
        _ => format!("{} {} {}", at.day, month_of(at.month), at.year),
    };
    tf!("{day} в {time}", "{day} at {time}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> Stamp {
        Stamp { year, month, day, hour, minute }
    }

    #[test]
    fn past_and_too_close_times_are_refused() {
        let now = 1_800_000_000;
        assert!(check(now - 10, now).is_err());
        assert!(check(now, now).is_err());
        assert!(check(now + MIN_AHEAD - 1, now).is_err());
        assert!(check(now + MIN_AHEAD, now).is_ok());
        assert!(check(now + MAX_AHEAD + 1, now).is_err());
    }

    #[test]
    fn calendar_round_trips() {
        assert_eq!(day_number(1970, 1, 1), 0);
        assert_eq!(weekday(day_number(2026, 12, 23)), 2);
        assert_eq!(days_in_month(2028, 2), 29);
        assert_eq!(days_in_month(2026, 12), 31);
        for days in [-1, 0, 59, 60, 20_000, 21_000] {
            let (y, m, d) = date_of(days);
            assert_eq!(day_number(y, m, d), days);
        }
    }

    #[test]
    fn local_time_round_trips_in_winter_and_summer() {
        for s in [stamp(2027, 1, 15, 9, 30), stamp(2027, 7, 15, 23, 45)] {
            assert_eq!(local(unix_of(s).unwrap()), s);
        }
    }

    #[test]
    fn near_days_are_named() {
        let today = stamp(2026, 12, 31, 12, 0);
        assert!(when(stamp(2026, 12, 31, 14, 5), today).ends_with("14:05"));
        assert_ne!(when(stamp(2027, 1, 1, 9, 0), today), when(stamp(2027, 1, 2, 9, 0), today));
        assert!(when(stamp(2027, 1, 2, 9, 0), today).contains("2027"));
    }

    #[test]
    fn an_album_is_one_entry_with_its_caption() {
        let item = |id, date, text: &str, group| Item { id, date, text: text.into(), media: Some("Фото".into()), silent: false, group };
        let out = entries(vec![item(3, 20, "", Some(7)), item(4, 20, "подпись", Some(7)), item(1, 10, "a", None)]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[1].ids, [3, 4]);
        assert_eq!((out[1].text_id, out[1].text.as_str()), (4, "подпись"));
    }
}
