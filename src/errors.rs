//! Ошибки Telegram и сети человеческими словами: чистые правила.

use crate::lang::tr;

/// Сколько просят подождать, из текста вида `rpc error 420: FLOOD_WAIT (value: 30)`.
fn wait_seconds(error: &str) -> Option<u32> {
    let rest = error.split_once("FLOOD_WAIT")?.1.split_once("value: ")?.1;
    rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

/// «30 с», «5 мин», «2 ч» — с округлением вверх.
fn span(seconds: u32) -> String {
    match seconds {
        0..=89 => tf!("{seconds} с", "{seconds} s"),
        90..=5399 => {
            let n = seconds.div_ceil(60);
            tf!("{n} мин", "{n} min")
        }
        _ => {
            let n = seconds.div_ceil(3600);
            tf!("{n} ч", "{n} h")
        }
    }
}

/// Жалоба потока обновлений на обрыв связи: пришло новое сообщение — она уже неправда.
/// «Не отправлено: …» сюда не входит: о пропавшем сообщении надо помнить.
pub fn stale_offline(error: &str) -> bool {
    error.starts_with("request error") && !error.contains("rpc error")
}

pub fn friendly(error: &str) -> String {
    if error.contains("request error") && !error.contains("rpc error") {
        return tr("Нет связи с Telegram. Проверьте интернет или прокси.", "No connection to Telegram. Check your internet or proxy.").to_string();
    }
    if error.contains("FLOOD_WAIT") {
        return match wait_seconds(error) {
            Some(s) => {
                let time = span(s);
                tf!("Слишком много попыток. Подождите {time}.", "Too many attempts. Wait {time}.")
            }
            None => tr("Telegram просит подождать: слишком много запросов", "Telegram asks to wait: too many requests").to_string(),
        };
    }
    if error.contains("MESSAGE_ID_INVALID") && error.contains("editMessage") {
        return tr("Это сообщение изменить нельзя", "This message cannot be edited").to_string();
    }
    let known = [
        ("MESSAGE_EDIT_TIME_EXPIRED", tr("Изменить уже нельзя: сообщение слишком старое", "Too old to edit")),
        ("MESSAGE_NOT_MODIFIED", tr("Вы ничего не изменили", "Nothing was changed")),
        ("PHONE_NUMBER_INVALID", tr("Такого номера нет. Наберите его полностью, с кодом страны.", "No such number. Type it in full, with the country code.")),
        ("PHONE_NUMBER_BANNED", tr("Этот номер заблокирован в Telegram", "This number is banned from Telegram")),
        ("PHONE_NUMBER_FLOOD", tr("Для этого номера слишком много попыток. Попробуйте позже.", "Too many attempts for this number. Try again later.")),
        ("PHONE_PASSWORD_FLOOD", tr("Слишком много попыток входа. Попробуйте позже.", "Too many sign-in attempts. Try again later.")),
        ("PHONE_CODE_EXPIRED", tr("Код устарел. Введите номер ещё раз.", "The code has expired. Enter the number again.")),
        ("PHONE_CODE_EMPTY", tr("Введите код", "Enter the code")),
        ("sign up with official", tr("Этот номер ещё не зарегистрирован в Telegram. Сначала создайте аккаунт в официальном приложении.", "This number has no Telegram account yet. Create one in the official app first.")),
        ("CHAT_GUEST_SEND_FORBIDDEN", tr("Чтобы писать здесь, нужно вступить в группу обсуждения", "Join the discussion group to write here")),
        ("CHAT_WRITE_FORBIDDEN", tr("Писать сюда нельзя", "You cannot write here")),
        ("USER_BANNED_IN_CHANNEL", tr("Telegram ограничил вам отправку в группы и каналы", "Telegram has limited your messages to groups and channels")),
        ("MESSAGE_TOO_LONG", tr("Сообщение слишком длинное", "The message is too long")),
        ("PEER_FLOOD", tr("Telegram временно не даёт писать незнакомым людям", "Telegram does not let you write to strangers for now")),
        ("FILE_PARTS_INVALID", tr("Файл слишком большой", "The file is too big")),
    ];
    known.iter().find(|(code, _)| error.contains(code)).map_or_else(|| error.to_string(), |(_, text)| text.to_string())
}

#[cfg(test)]
mod tests {
    use super::{friendly, span, stale_offline, wait_seconds};

    #[test]
    fn only_a_bare_network_error_goes_stale() {
        assert!(stale_offline("request error: read error, IO failed"));
        assert!(!stale_offline("request error: rpc error 400: PEER_FLOOD"));
        assert!(!stale_offline("Не отправлено: request error: read error"));
    }

    #[test]
    fn telegram_codes_become_words() {
        assert_eq!(wait_seconds("sign in error: rpc error 420: FLOOD_WAIT (value: 30) caused by auth.sendCode"), Some(30));
        assert_eq!(wait_seconds("FLOOD_WAIT"), None);
        for code in ["PHONE_NUMBER_INVALID", "PHONE_CODE_EXPIRED", "CHAT_WRITE_FORBIDDEN"] {
            let text = friendly(&format!("request error: rpc error 400: {code} caused by x"));
            assert!(!text.contains(code), "{text}");
        }
        assert_eq!(friendly("что-то своё"), "что-то своё");
        if !crate::settings::english() {
            assert_eq!((span(30), span(300), span(86_400)), ("30 с".to_string(), "5 мин".to_string(), "24 ч".to_string()));
            assert!(friendly("request error: io").starts_with("Нет связи"));
        }
    }
}
