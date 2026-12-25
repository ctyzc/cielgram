//! Служебный чат «Ответы»: копии ответов на мои сообщения в группах и комментариях.
//!
//! Номера в заголовке ответа там относятся к той группе, а не к самому чату «Ответы»,
//! поэтому цитата и переход берутся отдельно.

use crate::lang::tr;

/// Номер этого чата у Telegram — один для всех аккаунтов.
pub const CHAT: i64 = 1_271_266_957;

pub fn name() -> &'static str {
    tr("Ответы", "Replies")
}

/// Откуда пришёл ответ: название группы и моё сообщение, на которое ответили.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub group: String,
    pub text: String,
}

#[derive(Debug)]
pub enum Request {
    /// Узнать источники этих сообщений чата «Ответы».
    Sources { ids: Vec<i32> },
    /// «Посмотреть в чате».
    View { id: i32 },
}

#[derive(Debug)]
pub enum Reply {
    Sources(Vec<(i32, Source)>),
    /// Где открыть группу: на каком сообщении и в какой теме (0 — без темы).
    /// `post` — канал и пост, если это комментарий: тогда открывается обсуждение поста.
    Open { found: Box<crate::find::Found>, msg: i32, topic: i32, post: Option<(Box<crate::find::Found>, i32)> },
}
