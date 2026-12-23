//! Запрос перевода одного сообщения.

use crate::lang::tr;
use std::collections::HashMap;

use anyhow::Context as _;
use grammers_client::{Client, tl};
use grammers_session::types::PeerRef;

pub(super) async fn run(
    client: &Client,
    refs: &HashMap<i64, PeerRef>,
    chat: i64,
    id: i32,
    lang: String,
) -> Result<String, String> {
    let request = async {
        let peer = *refs.get(&chat).context(tr("чат не найден", "chat not found"))?;
        // Передаётся номер сообщения, а не текст: Telegram переводит то, что у него уже есть.
        let request = tl::functions::messages::TranslateText {
            peer: Some(peer.into()),
            id: Some(vec![id]),
            text: None,
            to_lang: lang,
            tone: None,
        };
        let tl::enums::messages::TranslatedText::TranslateResult(found) = client.invoke(&request).await?;
        let text = found.result.into_iter().map(|tl::enums::TextWithEntities::Entities(t)| t.text).next();
        text.filter(|t| !t.is_empty()).context(tr("пустой ответ", "empty answer"))
    };
    request.await.map_err(|e: anyhow::Error| crate::translate::explain(&e.to_string()))
}
