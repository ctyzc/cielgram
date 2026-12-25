//! Подписи для того, что cielgram не рисует: редкие вложения и служебные сообщения.

use crate::lang::tr;
use crate::model::{MediaInfo, MediaKind};
use grammers_client::tl::enums::{MessageAction as A, MessageMedia as M, PhoneCallDiscardReason as R};

/// Что написать вместо вложения, которое не умеем показать. `None` — показывать нечего:
/// это карточка ссылки или пустое место, либо вложение рисуется другим кодом.
pub(super) fn unsupported(media: &M) -> Option<String> {
    let what = match media {
        M::Empty | M::WebPage(_) | M::Photo(_) | M::Document(_) | M::Contact(_) | M::Poll(_) | M::Geo(_) | M::Venue(_) | M::GeoLive(_) | M::Dice(_) => return None,
        M::Game(g) => {
            let grammers_client::tl::enums::Game::Game(g) = &g.game;
            tf!("Игра «{}»", "Game “{}”", g.title)
        }
        M::Invoice(x) => tf!("Счёт «{}»", "Invoice “{}”", x.title),
        M::Story(_) => tr("Пересланная история", "Shared story").to_string(),
        M::Giveaway(_) => tr("Розыгрыш", "Giveaway").to_string(),
        M::GiveawayResults(_) => tr("Итоги розыгрыша", "Giveaway results").to_string(),
        M::PaidMedia(_) => tr("Платное вложение", "Paid media").to_string(),
        M::ToDo(_) => tr("Список задач", "Task list").to_string(),
        M::VideoStream(_) => tr("Трансляция", "Live stream").to_string(),
        _ => tr("Вложение нового вида", "A new kind of attachment").to_string(),
    };
    Some(tf!("{what}\ncielgram это не показывает: откройте в официальном Telegram", "{what}\ncielgram cannot show this: open it in the official Telegram"))
}

/// Звонок как вложение: по нему рисуется пузырь, а не служебная строка.
pub(super) fn call(a: &A) -> Option<MediaInfo> {
    let A::PhoneCall(c) = a else { return None };
    let label = match c.reason {
        Some(R::Missed) => "missed",
        Some(R::Busy) => "busy",
        _ => "",
    };
    Some(MediaInfo { kind: MediaKind::Call, label: label.into(), size: 0, w: 0, h: 0, duration: c.duration.unwrap_or(0), animated: c.video, poll: None, waveform: Vec::new(), round: false, unplayed: false })
}

pub(super) fn service_text(a: &A, who: &str) -> String {
    let who = if who.is_empty() { tr("Кто-то", "Someone") } else { who };
    match a {
        A::PinMessage => tf!("{who} закрепил(а) сообщение", "{who} pinned a message"),
        A::ChatCreate(_) | A::ChannelCreate(_) => tr("Чат создан", "Chat created").to_string(),
        A::ChatAddUser(_) => tf!("{who} добавил(а) участника", "{who} added a member"),
        A::ChatDeleteUser(_) => tf!("{who} удалил(а) участника", "{who} removed a member"),
        A::ChatJoinedByLink(_) | A::ChatJoinedByRequest => tf!("{who} присоединился(ась)", "{who} joined"),
        A::ChatEditTitle(t) => tf!("{who} изменил(а) название: {}", "{who} changed the title: {}", t.title),
        A::ChatEditPhoto(_) => tf!("{who} сменил(а) фото чата", "{who} changed the chat photo"),
        A::ChatDeletePhoto => tf!("{who} убрал(а) фото чата", "{who} removed the chat photo"),
        A::ChatMigrateTo(_) | A::ChannelMigrateFrom(_) => tr("Группа стала супергруппой", "The group became a supergroup").to_string(),
        A::TopicCreate(t) => tf!("{who} создал(а) тему «{}»", "{who} created the topic “{}”", t.title),
        A::TopicEdit(_) => tf!("{who} изменил(а) тему", "{who} changed a topic"),
        A::SetMessagesTtl(_) => tf!("{who} изменил(а) автоудаление сообщений", "{who} changed auto-delete"),
        A::PhoneCall(c) => match (&c.reason, c.duration) {
            (Some(R::Missed), _) => tr("Пропущенный звонок", "Missed call").to_string(),
            (Some(R::Busy), _) => tr("Звонок: занято", "Call: busy").to_string(),
            (_, Some(s)) if s > 0 => tf!("Звонок, {}", "Call, {}", crate::model::fmt_duration(s)),
            _ => tr("Звонок", "Call").to_string(),
        },
        A::GroupCall(c) => match c.duration {
            Some(s) => tf!("Групповой звонок закончен, {}", "Group call ended, {}", crate::model::fmt_duration(s)),
            None => tr("Начался групповой звонок", "Group call started").to_string(),
        },
        A::GroupCallScheduled(_) => tr("Запланирован групповой звонок", "Group call scheduled").to_string(),
        A::InviteToGroupCall(_) => tf!("{who} приглашает в групповой звонок", "{who} invites to the group call"),
        A::ConferenceCall(_) => tr("Групповой звонок", "Group call").to_string(),
        A::ContactSignUp => tf!("{who} теперь в Telegram", "{who} joined Telegram"),
        A::ScreenshotTaken => tf!("{who} сделал(а) снимок экрана", "{who} took a screenshot"),
        A::HistoryClear => tr("История очищена", "History cleared").to_string(),
        A::GameScore(g) => tf!("{who} набрал(а) {} в игре", "{who} scored {} in a game", g.score),
        A::CustomAction(c) => c.message.clone(),
        A::BotAllowed(_) => tr("Боту разрешено писать вам", "The bot is allowed to message you").to_string(),
        A::PaymentSent(_) | A::PaymentSentMe(_) => tr("Платёж", "Payment").to_string(),
        A::PaymentRefunded(_) => tr("Платёж возвращён", "Payment refunded").to_string(),
        A::GiftPremium(_) | A::GiftCode(_) | A::GiftStars(_) | A::GiftTon(_) | A::PrizeStars(_) | A::StarGift(_) | A::StarGiftUnique(_) => tf!("{who}: подарок", "{who}: a gift"),
        A::GiveawayLaunch(_) => tr("Начался розыгрыш", "A giveaway started").to_string(),
        A::GiveawayResults(_) => tr("Розыгрыш завершён", "The giveaway ended").to_string(),
        A::BoostApply(_) => tf!("{who} поддержал(а) группу", "{who} boosted the group"),
        A::SetChatTheme(_) => tf!("{who} изменил(а) оформление чата", "{who} changed the chat theme"),
        A::SetChatWallPaper(_) => tf!("{who} изменил(а) обои чата", "{who} changed the chat wallpaper"),
        A::SuggestProfilePhoto(_) => tf!("{who} предложил(а) фото профиля", "{who} suggested a profile photo"),
        A::SuggestBirthday(_) => tf!("{who} предложил(а) указать день рождения", "{who} suggested adding a birthday"),
        A::WebViewDataSent(_) | A::WebViewDataSentMe(_) => tr("Данные отправлены боту", "Data sent to the bot").to_string(),
        _ => tr("Служебное сообщение", "Service message").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{A, M, service_text, unsupported};
    use grammers_client::tl;

    #[test]
    fn the_chat_list_names_events_and_bare_attachments() {
        let peer = tl::enums::Peer::User(tl::types::PeerUser { user_id: 1 });
        let call = A::PhoneCall(tl::types::MessageActionPhoneCall { video: false, call_id: 1, reason: None, duration: Some(65) });
        let added = A::ChatAddUser(tl::types::MessageActionChatAddUser { users: vec![2] });
        let event = |action| {
            tl::enums::Message::Service(tl::types::MessageService {
                out: false, mentioned: false, media_unread: false, reactions_are_possible: false, silent: false, post: false, legacy: false,
                id: 7, from_id: None, peer_id: peer.clone(), saved_peer_id: None, reply_to: None, date: 1, action, reactions: None, ttl_period: None,
            })
        };
        assert!(super::super::list_line(&event(call), "Анна").contains("1:05"));
        assert!(super::super::list_line(&event(added), "Анна").starts_with("Анна"));
    }

    #[test]
    fn unknown_things_still_have_a_line() {
        let text = unsupported(&M::Unsupported).unwrap();
        assert!(text.lines().count() == 2, "{text}");
        assert_eq!(unsupported(&M::Empty), None);
        let call = |reason, duration| A::PhoneCall(tl::types::MessageActionPhoneCall { video: false, call_id: 1, reason, duration });
        assert!(service_text(&call(Some(tl::enums::PhoneCallDiscardReason::Missed), None), "").contains("ропущ") || crate::settings::english());
        assert!(service_text(&call(None, Some(65)), "").contains("1:05"));
        assert!(service_text(&A::ContactSignUp, "Анна").starts_with("Анна"));
    }
}
