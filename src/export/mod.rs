//! Экспорт чата в файл: общие типы. Про grammers и GPUI здесь не знают.

pub mod name;
pub mod render;
pub mod run;

use std::path::PathBuf;

use crate::model::{MediaKind, Msg};

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Options {
    pub chat: i64,
    pub title: String,
    /// Unix-время начала; `None`: с самого начала.
    pub from: Option<i64>,
    /// Не включая это время.
    pub to: Option<i64>,
    pub photos: bool,
    pub videos: bool,
    pub voice: bool,
    pub files: bool,
    pub stickers: bool,
    pub max_file: Option<u64>,
    pub html: bool,
    pub json: bool,
    /// В этой папке создаётся своя папка выгрузки.
    pub parent: PathBuf,
}

#[derive(Debug)]
pub enum Request {
    /// Можно ли выгружать этот чат и есть ли незаконченная выгрузка.
    Check { chat: i64 },
    Start(Options),
    Resume { chat: i64 },
    /// Забыть незаконченную выгрузку; сохранённые файлы не трогаем.
    Discard { chat: i64 },
    Cancel,
}

#[derive(Debug)]
pub enum Reply {
    Checked { chat: i64, allowed: bool, unfinished: Option<PathBuf> },
    Progress { chat: i64, stat: Stat },
    Done { chat: i64, dir: PathBuf, stat: Stat },
    /// Остановлено по кнопке; продолжить можно с того же места.
    Stopped { chat: i64, dir: PathBuf },
    Failed { chat: i64, error: String },
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Stat {
    pub messages: u64,
    pub files: u64,
    pub bytes: u64,
    pub skipped: u64,
    /// Старую переписку группы прочитать нельзя, выгрузка идёт без неё.
    #[serde(default)]
    pub old_missed: bool,
    /// Чем занят сейчас.
    #[serde(skip)]
    pub now: Now,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Now {
    #[default]
    Messages,
    File { name: String, percent: u8 },
    /// Telegram просит подождать.
    Waiting { seconds: u64 },
    Rendering,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Skip {
    /// Автор запретил сохранять.
    Protected,
    /// Исчезающее фото или видео.
    Expiring,
    TooBig,
    NotSelected,
    Unsupported,
    Failed,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Attachment {
    None,
    /// Путь внутри папки выгрузки, через `/`.
    Saved { rel: String, size: u64 },
    Skipped(Skip),
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Record {
    pub msg: Msg,
    pub attachment: Attachment,
}

/// Берём ли вложение такого вида и размера. Размер 0: неизвестен.
pub fn wants(o: &Options, kind: MediaKind, size: u64) -> Result<(), Skip> {
    let on = match kind {
        MediaKind::Photo => o.photos,
        MediaKind::Video => o.videos,
        MediaKind::Voice => o.voice,
        MediaKind::Audio | MediaKind::File => o.files,
        MediaKind::Sticker => o.stickers,
        MediaKind::Other | MediaKind::Call => return Err(Skip::Unsupported),
    };
    if !on {
        return Err(Skip::NotSelected);
    }
    match o.max_file {
        Some(max) if size > max => Err(Skip::TooBig),
        _ => Ok(()),
    }
}

/// «ДД.ММ.ГГГГ» → Unix-время местной полуночи; `offset` — сдвиг пояса в секундах.
pub fn parse_day(text: &str, offset: i64) -> Option<i64> {
    let mut parts = text.trim().split('.');
    let (d, m, y) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || y.len() != 4 {
        return None;
    }
    let (d, m, y): (i64, i64, i64) = (d.parse().ok()?, m.parse().ok()?, y.parse().ok()?);
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let len = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + i64::from(leap),
        _ => return None,
    };
    if !(1..=len).contains(&d) || !(1970..=9999).contains(&y) {
        return None;
    }
    // Дни от 1970-01-01 по гражданскому календарю.
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146097 + doe - 719468) * 86400 - offset)
}

#[cfg(test)]
pub(crate) fn test_options() -> Options {
    Options {
        chat: 1,
        title: "Чат".into(),
        from: None,
        to: None,
        photos: true,
        videos: true,
        voice: true,
        files: true,
        stickers: true,
        max_file: None,
        html: true,
        json: true,
        parent: std::env::temp_dir(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days() {
        assert_eq!(parse_day("01.01.1970", 0), Some(0));
        assert_eq!(parse_day("14.11.2023", 0), Some(1_699_920_000));
        assert_eq!(parse_day("01.01.1970", 3600), Some(-3600));
        assert!(parse_day("29.02.2024", 0).is_some());
        for bad in ["29.02.2023", "31.04.2024", "1.13.2024", "01.01.24", "", "01.01.2024.1"] {
            assert_eq!(parse_day(bad, 0), None, "{bad}");
        }
    }

    #[test]
    fn switches_and_limit() {
        let mut o = test_options();
        o.max_file = Some(10);
        assert_eq!(wants(&o, MediaKind::Photo, 10), Ok(()));
        assert_eq!(wants(&o, MediaKind::Photo, 11), Err(Skip::TooBig));
        o.voice = false;
        assert_eq!(wants(&o, MediaKind::Voice, 1), Err(Skip::NotSelected));
        assert_eq!(wants(&o, MediaKind::Other, 1), Err(Skip::Unsupported));
    }
}
