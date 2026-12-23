//! Свой профиль: имя, @username, «о себе», фото. Здесь данные и проверки;
//! запросы в `tg/me.rs`, страница в `ui/me.rs`.

use std::path::PathBuf;

use crate::lang::tr;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    pub id: i64,
    pub first: String,
    pub last: String,
    pub username: String,
    pub about: String,
    pub premium: bool,
    pub photo: Option<PathBuf>,
    /// Есть фото, которое можно убрать (даже если оно ещё не скачалось).
    pub has_photo: bool,
}

impl Profile {
    /// Сколько букв Telegram разрешает в «о себе».
    pub fn about_limit(&self) -> usize {
        if self.premium { 140 } else { 70 }
    }

    pub fn name(&self) -> String {
        format!("{} {}", self.first, self.last).trim().to_string()
    }
}

#[derive(Clone, Debug)]
pub enum Request {
    Load,
    Save { first: String, last: String, about: String },
    /// Пустое имя убирает @username.
    Username(String),
    SetPhoto(PathBuf),
    RemovePhoto,
}

#[derive(Debug)]
pub enum Reply {
    Profile(Profile),
    Failed(String),
}

/// Почему имя и «о себе» не отправить; `None` — можно.
pub fn check_details(first: &str, about: &str, limit: usize) -> Option<String> {
    if first.trim().is_empty() {
        return Some(tr("Имя не может быть пустым", "The first name cannot be empty").into());
    }
    let long = about.trim().chars().count();
    (long > limit).then(|| tf!("«О себе» длиннее {limit} знаков: сейчас {long}", "The bio is longer than {limit} characters: {long} now"))
}

/// Правила Telegram для @username; пустое разрешено (убрать).
pub fn check_username(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return None;
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Some(tr("Только латинские буквы, цифры и подчёркивание", "Only Latin letters, digits and underscores"));
    }
    if !(5..=32).contains(&name.len()) {
        return Some(tr("От 5 до 32 знаков", "From 5 to 32 characters"));
    }
    if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return Some(tr("Начинается с буквы", "Must start with a letter"));
    }
    if name.ends_with('_') || name.contains("__") {
        return Some(tr("Без подчёркивания в конце и двух подряд", "No underscore at the end or two in a row"));
    }
    None
}

/// Вопрос перед сменой или удалением занятого вами @username.
pub fn confirm_username(old: &str, new: &str) -> String {
    if new.is_empty() {
        tf!("Убрать @{old}? Ссылка t.me/{old} перестанет вести к вам, а имя сможет занять кто угодно.", "Remove @{old}? The link t.me/{old} will stop leading to you and anyone can take the name.")
    } else {
        tf!("Сменить @{old} на @{new}? Ссылка t.me/{old} перестанет вести к вам, а старое имя сможет занять кто угодно.", "Change @{old} to @{new}? The link t.me/{old} will stop leading to you and anyone can take the old name.")
    }
}

/// Частые отказы Telegram по-человечески.
pub fn explain(error: &str) -> String {
    let known = [
        ("USERNAME_OCCUPIED", tr("это имя пользователя уже занято", "this username is taken")),
        ("USERNAME_PURCHASE_AVAILABLE", tr("это имя можно только купить на Fragment", "this username is only sold on Fragment")),
        ("USERNAME_INVALID", tr("такое имя пользователя не подходит", "this username is not allowed")),
        ("FIRSTNAME_INVALID", tr("такое имя не подходит", "this name is not allowed")),
        ("ABOUT_TOO_LONG", tr("«о себе» слишком длинное", "the bio is too long")),
        ("PHOTO_CROP_SIZE_SMALL", tr("фото слишком маленькое", "the photo is too small")),
        ("FLOOD_WAIT", tr("Telegram просит подождать: слишком много запросов", "Telegram asks to wait: too many requests")),
    ];
    known.iter().find(|(code, _)| error.contains(code)).map_or_else(|| error.to_string(), |(_, text)| text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn username_rules() {
        for ok in ["", "anna_1", "abcde"] {
            assert_eq!(check_username(ok), None, "{ok}");
        }
        for bad in ["abcd", "1anna", "anna_", "an__na", "анна_а", "a b c d"] {
            assert!(check_username(bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn name_is_required_and_bio_is_limited() {
        assert!(check_details("  ", "", 70).is_some());
        assert!(check_details("Анна", &"я".repeat(70), 70).is_none());
        assert!(check_details("Анна", &"я".repeat(71), 70).is_some());
    }

    #[test]
    fn question_names_the_old_username() {
        assert!(confirm_username("old_name", "").contains("@old_name"));
        let change = confirm_username("old_name", "new_name");
        assert!(change.contains("@old_name") && change.contains("@new_name"));
    }
}
