//! Кастомные эмодзи из текста сообщений: узнаём, какие файлы за ними стоят, и качаем их в кэш превью.

use std::{collections::HashSet, sync::Mutex};

use grammers_client::{Client, media::Document, message::Message, tl};

use super::{Previews, Tx};
use crate::model::Event;

/// Уже спрошенные; при ошибке убираются, чтобы спросить снова.
static ASKED: Mutex<Option<HashSet<i64>>> = Mutex::new(None);

fn asked(change: impl FnOnce(&mut HashSet<i64>) -> bool) -> bool {
    ASKED.lock().map(|mut a| change(a.get_or_insert_default())).unwrap_or(false)
}

pub(super) fn reset() {
    if let Ok(mut a) = ASKED.lock() {
        *a = None;
    }
}

/// Номера кастомных эмодзи в тексте, без повторов.
fn ids(entities: &[tl::enums::MessageEntity]) -> Vec<i64> {
    let mut seen = HashSet::new();
    entities
        .iter()
        .filter_map(|e| match e {
            tl::enums::MessageEntity::CustomEmoji(x) => Some(x.document_id),
            _ => None,
        })
        .filter(|id| seen.insert(*id))
        .collect()
}

pub(super) fn want(previews: &Previews, client: &Client, tx: &Tx, m: &Message) {
    let mut found = m.fmt_entities().map(|e| ids(e)).unwrap_or_default();
    // Кастомные реакции под сообщением.
    found.extend(super::reactions(m).iter().filter_map(|r| crate::reactions::custom_id(&r.emoji)));
    want_ids(previews, client, tx, found);
}

pub(super) fn want_ids(previews: &Previews, client: &Client, tx: &Tx, found: Vec<i64>) {
    let mut missing = Vec::new();
    for id in found {
        let cached = ["webp", "tgs", "webm"]
            .into_iter()
            .map(|ext| previews.dir.join(format!("emoji_{id}.{ext}")))
            .find(|p| p.exists());
        match cached {
            Some(path) => {
                let tx = tx.clone();
                tokio::spawn(async move {
                    let _ = tx.send(Event::EmojiReady { id, path }).await;
                });
            }
            None if asked(|a| a.insert(id)) => missing.push(id),
            None => {}
        }
    }
    // Telegram отдаёт не больше двухсот за раз.
    for batch in missing.chunks(100) {
        let (previews, client, tx, batch) = (previews.clone(), client.clone(), tx.clone(), batch.to_vec());
        tokio::spawn(async move { fetch(previews, client, tx, batch).await });
    }
}

async fn fetch(previews: Previews, client: Client, tx: Tx, batch: Vec<i64>) {
    let Ok(_permit) = previews.gate.acquire().await else { return };
    let request = tl::functions::messages::GetCustomEmojiDocuments { document_id: batch.clone() };
    let Ok(found) = client.invoke(&request).await else {
        asked(|a| {
            batch.iter().for_each(|id| _ = a.remove(id));
            true
        });
        return;
    };
    for document in found {
        let tl::enums::Document::Document(raw) = &document else { continue };
        let id = raw.id;
        let ext = match raw.mime_type.as_str() {
            "image/webp" => "webp",
            "application/x-tgsticker" => "tgs",
            "video/webm" => "webm",
            _ => continue,
        };
        // Как у стикеров: заметно больше настоящих не качаем.
        if !batch.contains(&id) || raw.size >= 1 << 20 {
            continue;
        }
        let media = Document::from_raw_media(tl::types::MessageMediaDocument {
            nopremium: false,
            spoiler: false,
            video: false,
            round: false,
            voice: false,
            document: Some(document),
            alt_documents: None,
            video_cover: None,
            video_timestamp: None,
            ttl_seconds: None,
        });
        let path = previews.dir.join(format!("emoji_{id}.{ext}"));
        let part = path.with_extension("part");
        if super::save_sealed(&client, &media, &part).await.is_ok() && std::fs::rename(&part, &path).is_ok() {
            let _ = tx.send(Event::EmojiReady { id, path }).await;
        } else {
            asked(|a| a.remove(&id));
        }
    }
}
