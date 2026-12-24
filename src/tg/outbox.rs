//! Отправка текста, которая переживает обрыв связи. Повтор идёт с тем же `random_id`,
//! поэтому сервер не примет одно сообщение дважды.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use grammers_session::types::PeerRef;
use grammers_client::{Client, tl};
use grammers_mtsender::InvocationError;

use super::{Event, Tx};

/// Неповторяющееся число для `random_id` и пинга.
pub(super) fn random_id() -> i64 {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    let seed = (now, std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
    let hasher = std::collections::hash_map::RandomState::new();
    std::hash::BuildHasher::hash_one(&hasher, seed) as i64
}

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    /// Сервер уже получил это сообщение с прошлой попытки.
    Delivered,
    /// Связи нет: повторять, пока не появится.
    Offline,
    /// Сбой на сервере: повторить несколько раз.
    Busy,
    Refused,
}

fn judge(error: &InvocationError) -> Verdict {
    match error {
        InvocationError::Rpc(e) if e.name == "RANDOM_ID_DUPLICATE" => Verdict::Delivered,
        InvocationError::Rpc(e) if e.code >= 500 || e.code < 0 => Verdict::Busy,
        InvocationError::Dropped(why) if why.contains("too large") => Verdict::Refused,
        e if super::net::is_network(e) => Verdict::Offline,
        _ => Verdict::Refused,
    }
}

/// Номер отправленного сообщения из ответа сервера.
fn sent_id(updates: &tl::enums::Updates, random: i64) -> Option<i32> {
    use tl::enums::{Update, Updates};
    let list = match updates {
        Updates::UpdateShortSentMessage(u) => return Some(u.id),
        Updates::Updates(u) => &u.updates,
        Updates::Combined(u) => &u.updates,
        _ => return None,
    };
    list.iter().find_map(|u| match u {
        Update::MessageId(m) if m.random_id == random => Some(m.id),
        _ => None,
    })
}

const ANSWER: Duration = Duration::from_secs(20);
const PAUSE: Duration = Duration::from_secs(3);
const BUSY_TRIES: u8 = 5;

/// Отправляет `request` до успеха или отказа. `None` — дошло, но номер неизвестен.
/// Пока связи нет, окно знает, что сообщения этого чата ждут.
pub(super) async fn deliver(client: &Client, tx: &Tx, chat: i64, request: &tl::functions::messages::SendMessage) -> Result<Option<i32>, InvocationError> {
    let mut waiting = false;
    let mut busy = 0;
    let result = loop {
        let error = match tokio::time::timeout(ANSWER, client.invoke(request)).await {
            Ok(Ok(updates)) => break Ok(sent_id(&updates, request.random_id)),
            Ok(Err(e)) => e,
            Err(_) => InvocationError::Io(std::io::ErrorKind::TimedOut.into()),
        };
        match judge(&error) {
            Verdict::Delivered => break Ok(None),
            Verdict::Offline => {}
            Verdict::Busy if busy < BUSY_TRIES => busy += 1,
            _ => break Err(error),
        }
        if !waiting {
            waiting = true;
            let _ = tx.send(Event::Waiting { chat, on: true }).await;
        }
        tokio::time::sleep(PAUSE).await;
    };
    if waiting {
        let _ = tx.send(Event::Waiting { chat, on: false }).await;
    }
    result
}

/// Заготовка запроса: ровно то, что отправил бы `send_message` из grammers.
pub(super) fn request(
    peer: PeerRef,
    text: String,
    entities: Vec<tl::enums::MessageEntity>,
    reply_to: Option<tl::enums::InputReplyTo>,
) -> tl::functions::messages::SendMessage {
    tl::functions::messages::SendMessage {
        no_webpage: false,
        silent: false,
        background: false,
        clear_draft: false,
        peer: peer.into(),
        reply_to,
        message: text,
        random_id: random_id(),
        reply_markup: None,
        entities: (!entities.is_empty()).then_some(entities),
        schedule_date: None,
        schedule_repeat_period: None,
        send_as: None,
        noforwards: false,
        update_stickersets_order: false,
        invert_media: false,
        quick_reply_shortcut: None,
        effect: None,
        allow_paid_floodskip: false,
        allow_paid_stars: None,
        suggested_post: None,
        rich_message: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rpc(code: i32, name: &str) -> InvocationError {
        InvocationError::Rpc(grammers_mtsender::RpcError { code, name: name.into(), value: None, caused_by: None })
    }

    #[test]
    fn only_lost_link_and_server_trouble_are_retried() {
        assert_eq!(judge(&InvocationError::Io(std::io::ErrorKind::ConnectionReset.into())), Verdict::Offline);
        assert_eq!(judge(&rpc(500, "RANDOM_ID_DUPLICATE")), Verdict::Delivered);
        assert_eq!(judge(&rpc(500, "INTERNAL")), Verdict::Busy);
        assert_eq!(judge(&rpc(403, "CHAT_WRITE_FORBIDDEN")), Verdict::Refused);
        assert_eq!(judge(&InvocationError::Dropped("request body is too large")), Verdict::Refused);
        assert_ne!(random_id(), random_id());
    }
}
