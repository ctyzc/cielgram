//! Истории через Telegram: список, файлы, отметка о просмотре, реакция, ответ, скрытие,
//! публикация и удаление своих.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

use grammers_client::{Client, media::Media, peer, tl};

use super::{Refs, Tx};
use crate::lang::tr;
use crate::model::Event;
use crate::stories::{Audience, Draft, MAX_SECONDS, Person, Reply, Request, Story, may_report};

/// Страниц общего списка: дальше стольких людей не читаем.
const PAGES: usize = 5;
/// Видео крупнее этого не качаем.
const MAX_BYTES: usize = 100 << 20;

/// Адреса авторов историй: не у всех есть чат в списке.
static PEERS: LazyLock<Mutex<HashMap<i64, tl::enums::InputPeer>>> = LazyLock::new(Default::default);
/// Вложения уже полученных историй.
static FILES: LazyLock<Mutex<HashMap<(i64, i32), tl::enums::MessageMedia>>> = LazyLock::new(Default::default);
/// Свой номер: свои истории не отмечаются.
static OWN: LazyLock<Mutex<Option<i64>>> = LazyLock::new(Default::default);
/// Что сейчас качается.
static BUSY: LazyLock<Mutex<std::collections::HashSet<(i64, i32)>>> = LazyLock::new(Default::default);

pub async fn run(client: &Client, tx: &Tx, refs: &Refs, request: Request) {
    let failed = match &request {
        Request::Media { peer, id } => Some((*peer, *id)),
        _ => None,
    };
    let posting = matches!(request, Request::Post(_));
    // Обновление списка в фоне: не вышло — ряда просто нет.
    let quiet = matches!(request, Request::Fetch | Request::Peer { .. } | Request::Seen { .. } | Request::Viewed { .. } | Request::Posted { .. } | Request::Thumbs { .. });
    if let Err(e) = handle(client, tx, refs, request).await {
        let error = e.to_string();
        let reply = match failed {
            Some((peer, id)) => Reply::Failed { peer, id, error },
            None if quiet => return,
            None if posting => Reply::PublishFailed(explain(&error)),
            None => Reply::Error(error),
        };
        let _ = tx.send(Event::Stories(reply)).await;
    }
}

fn input(refs: &Refs, peer: i64) -> anyhow::Result<tl::enums::InputPeer> {
    if let Some(found) = PEERS.lock().ok().and_then(|p| p.get(&peer).cloned()) {
        return Ok(found);
    }
    let known = refs.lock().ok().and_then(|r| r.get(&peer).copied());
    known.map(Into::into).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))
}

/// Запрос о просмотре. `None` — сообщать нельзя.
fn seen_request(ghost: bool, own: bool, peer: tl::enums::InputPeer, id: i32) -> Option<tl::functions::stories::ReadStories> {
    may_report(ghost, own).then_some(tl::functions::stories::ReadStories { peer, max_id: id })
}

fn dialog_id(p: &tl::enums::Peer) -> i64 {
    use grammers_session::types::PeerId;
    match p {
        tl::enums::Peer::User(x) => PeerId::user_unchecked(x.user_id),
        tl::enums::Peer::Chat(x) => PeerId::chat_unchecked(x.chat_id),
        tl::enums::Peer::Channel(x) => PeerId::channel_unchecked(x.channel_id),
    }
    .bot_api_dialog_id_unchecked()
}

/// Просмотр истории из профиля. `None` — сообщать нельзя.
fn viewed_request(ghost: bool, own: bool, peer: tl::enums::InputPeer, id: i32) -> Option<tl::functions::stories::IncrementStoryViews> {
    may_report(ghost, own).then_some(tl::functions::stories::IncrementStoryViews { peer, id: vec![id] })
}

fn own(peer: i64) -> bool {
    OWN.lock().ok().is_some_and(|o| *o == Some(peer))
}

/// Убраны ли истории этого собеседника из ряда.
fn is_hidden(who: &peer::Peer) -> bool {
    match who {
        peer::Peer::User(u) => matches!(&u.raw, tl::enums::User::User(x) if x.stories_hidden),
        peer::Peer::Channel(c) => c.raw.stories_hidden,
        peer::Peer::Group(g) => matches!(&g.raw, tl::enums::Chat::Channel(x) if x.stories_hidden),
        _ => false,
    }
}

/// Описание истории. У пропущенных подробностей нет: они придут вместе с файлом.
fn story(peer: i64, item: &tl::enums::StoryItem) -> Option<Story> {
    use tl::enums::StoryItem as S;
    match item {
        S::Item(x) => {
            if let Ok(mut f) = FILES.lock() {
                f.insert((peer, x.id), x.media.clone());
            }
            Some(Story {
                id: x.id,
                date: i64::from(x.date),
                expires: i64::from(x.expire_date),
                caption: x.caption.clone().unwrap_or_default(),
                video: matches!(&x.media, tl::enums::MessageMedia::Document(_)),
                reaction: match &x.sent_reaction {
                    Some(tl::enums::Reaction::Emoji(e)) => Some(e.emoticon.clone()),
                    _ => None,
                },
            })
        }
        S::Skipped(x) => Some(Story { id: x.id, date: i64::from(x.date), expires: i64::from(x.expire_date), ..Default::default() }),
        S::Deleted(_) => None,
    }
}

/// Кто есть кто в ответе: имя и сам собеседник (для фото).
fn peers(client: &Client, users: Vec<tl::enums::User>, chats: Vec<tl::enums::Chat>) -> HashMap<i64, peer::Peer> {
    let mut out = HashMap::new();
    for u in users {
        let tl::enums::User::User(raw) = &u else { continue };
        let id = dialog_id(&tl::types::PeerUser { user_id: raw.id }.into());
        if raw.is_self {
            if let Ok(mut own) = OWN.lock() {
                *own = Some(id);
            }
        }
        if let (Some(access_hash), false, Ok(mut known)) = (raw.access_hash, raw.min, PEERS.lock()) {
            known.insert(id, tl::types::InputPeerUser { user_id: raw.id, access_hash }.into());
        }
        out.insert(id, peer::Peer::User(peer::User::from_raw(client, u)));
    }
    for c in chats {
        let tl::enums::Chat::Channel(raw) = &c else { continue };
        let (channel_id, access_hash, min) = (raw.id, raw.access_hash, raw.min);
        let id = dialog_id(&tl::types::PeerChannel { channel_id }.into());
        if let (Some(access_hash), false, Ok(mut known)) = (access_hash, min, PEERS.lock()) {
            known.insert(id, tl::types::InputPeerChannel { channel_id, access_hash }.into());
        }
        out.insert(id, peer::Peer::from_raw(client, c));
    }
    out
}

fn person(found: &tl::enums::PeerStories, known: &HashMap<i64, peer::Peer>) -> Person {
    let tl::enums::PeerStories::Stories(x) = found;
    let id = dialog_id(&x.peer);
    Person {
        id,
        name: known.get(&id).and_then(|p| p.name()).unwrap_or(tr("Без имени", "No name")).to_string(),
        avatar: None,
        me: OWN.lock().ok().is_some_and(|o| *o == Some(id)),
        hidden: known.get(&id).is_some_and(is_hidden),
        read: x.max_read_id.unwrap_or(0),
        stories: x.stories.iter().filter_map(|s| story(id, s)).collect(),
    }
}

/// Номера людей и историй у аккаунтов пересекаются, а ключи доступа у каждого свои.
pub(super) fn reset() {
    if let Ok(mut p) = PEERS.lock() {
        p.clear();
    }
    if let Ok(mut f) = FILES.lock() {
        f.clear();
    }
    if let Ok(mut o) = OWN.lock() {
        *o = None;
    }
    if let Ok(mut b) = BUSY.lock() {
        b.clear();
    }
}

fn avatar_dir() -> Option<PathBuf> {
    super::data().map(|d| d.join("avatars"))
}

/// Фото авторов: уже скачанные подставляются сразу, остальные придут позже.
fn avatars(client: &Client, tx: &Tx, people: &mut [Person], known: &HashMap<i64, peer::Peer>) {
    let Some(dir) = avatar_dir() else { return };
    let mut missing = Vec::new();
    for p in people {
        let path = dir.join(format!("{}.jpg", p.id));
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > 0) {
            p.avatar = Some(path);
        } else if let Some(who) = known.get(&p.id) {
            missing.push((p.id, path, who.clone()));
        }
    }
    let (client, tx) = (client.clone(), tx.clone());
    tokio::spawn(async move {
        for (id, path, who) in missing {
            let Ok(Some(photo)) = who.photo(false).await else { continue };
            // Своё расширение: то же фото может качать список чатов.
            let part = path.with_extension("story-part");
            if super::save_sealed(&client, &photo, &part).await.is_ok() && std::fs::rename(&part, &path).is_ok() {
                let _ = tx.send(Event::Stories(Reply::Avatar { peer: id, path })).await;
            }
        }
    });
}

async fn all(client: &Client, hidden: bool) -> anyhow::Result<(Vec<tl::enums::PeerStories>, Vec<tl::enums::User>, Vec<tl::enums::Chat>)> {
    let (mut stories, mut users, mut chats) = (Vec::new(), Vec::new(), Vec::new());
    let mut state = None;
    for _ in 0..PAGES {
        let request = tl::functions::stories::GetAllStories { next: state.is_some(), hidden, state: state.take() };
        let tl::enums::stories::AllStories::Stories(page) = client.invoke(&request).await? else { break };
        stories.extend(page.peer_stories);
        users.extend(page.users);
        chats.extend(page.chats);
        if !page.has_more {
            break;
        }
        state = Some(page.state);
    }
    Ok((stories, users, chats))
}

async fn handle(client: &Client, tx: &Tx, refs: &Refs, request: Request) -> anyhow::Result<()> {
    let send = |r: Reply| tx.send(Event::Stories(r));
    match request {
        Request::Fetch => {
            let _ = send(Reply::Own { peer: ensure_own(client).await? }).await;
            let mut people = Vec::new();
            for hidden in [false, true] {
                let (found, users, chats) = all(client, hidden).await?;
                let known = peers(client, users, chats);
                people.extend(found.iter().map(|s| Person { hidden, ..person(s, &known) }));
                avatars(client, tx, &mut people, &known);
            }
            let _ = send(Reply::All(people)).await;
        }
        Request::Peer { peer } => {
            let request = tl::functions::stories::GetPeerStories { peer: input(refs, peer)? };
            let tl::enums::stories::PeerStories::Stories(x) = client.invoke(&request).await?;
            let known = peers(client, x.users, x.chats);
            let mut people = [person(&x.stories, &known)];
            avatars(client, tx, &mut people, &known);
            let [one] = people;
            let _ = send(Reply::Peer(one)).await;
        }
        Request::Media { peer, id } => {
            if !BUSY.lock().map(|mut b| b.insert((peer, id))).unwrap_or(false) {
                return Ok(());
            }
            let done = media(client, refs, peer, id).await;
            if let Ok(mut b) = BUSY.lock() {
                b.remove(&(peer, id));
            }
            let (story, path) = done?;
            let _ = send(Reply::Ready { peer, story, path }).await;
        }
        Request::Seen { peer, id } => {
            if let Some(request) = seen_request(crate::settings::ghost(), own(peer), input(refs, peer)?, id) {
                client.invoke(&request).await?;
            }
        }
        Request::React { peer, id, emoji } => {
            let reaction = match emoji {
                Some(emoticon) => tl::types::ReactionEmoji { emoticon }.into(),
                None => tl::enums::Reaction::Empty,
            };
            client
                .invoke(&tl::functions::stories::SendReaction { add_to_recent: false, peer: input(refs, peer)?, story_id: id, reaction })
                .await?;
        }
        Request::Reply { peer, id, text } => {
            reply(client, input(refs, peer)?, id, text).await?;
            let _ = send(Reply::Sent { peer }).await;
        }
        Request::Hide { peer, hidden } => {
            let request = tl::functions::stories::TogglePeerStoriesHidden { peer: input(refs, peer)?, hidden };
            if let Err(e) = client.invoke(&request).await {
                // Окно уже переставило: возвращаем как есть на самом деле.
                Box::pin(handle(client, tx, refs, Request::Fetch)).await?;
                return Err(e.into());
            }
        }
        Request::Post(draft) => {
            let own = ensure_own(client).await?;
            post(client, draft).await?;
            let _ = send(Reply::Published).await;
            // Уже опубликовано: не получилось перечитать — история придёт с обновлением.
            let _ = Box::pin(handle(client, tx, refs, Request::Peer { peer: own })).await;
        }
        Request::Delete { id } => {
            let request = tl::functions::stories::DeleteStories { peer: tl::enums::InputPeer::PeerSelf, id: vec![id] };
            client.invoke(&request).await?;
            let _ = send(Reply::Deleted { id }).await;
        }
        // Только для демо.
        Request::Sample { .. } => {}
        Request::Viewed { peer, id } => {
            if let Some(request) = viewed_request(crate::settings::ghost(), own(peer), input(refs, peer)?, id) {
                client.invoke(&request).await?;
            }
        }
        Request::Posted { peer, before } => {
            let request = tl::functions::stories::GetPinnedStories { peer: input(refs, peer)?, offset_id: before, limit: 30 };
            let tl::enums::stories::Stories::Stories(x) = client.invoke(&request).await?;
            peers(client, x.users, x.chats);
            let stories = x.stories.iter().filter_map(|s| story(peer, s)).collect();
            let _ = send(Reply::Posted { peer, before, total: x.count, stories }).await;
        }
        Request::Thumbs { peer, ids } => {
            for id in ids {
                // Не вышло — в сетке останется пустая плитка.
                if let Ok(path) = thumb(client, peer, id).await {
                    let _ = send(Reply::Thumb { peer, id, path }).await;
                }
            }
        }
    }
    Ok(())
}

/// Свой номер; по нему свои истории отличаются от чужих.
async fn ensure_own(client: &Client) -> anyhow::Result<i64> {
    if let Some(found) = OWN.lock().ok().and_then(|o| *o) {
        return Ok(found);
    }
    let id = client.get_me().await?.id().bot_api_dialog_id_unchecked();
    if let Ok(mut own) = OWN.lock() {
        *own = Some(id);
    }
    if let Ok(mut peers) = PEERS.lock() {
        peers.insert(id, tl::enums::InputPeer::PeerSelf);
    }
    Ok(id)
}

/// Отказы Telegram словами.
fn explain(error: &str) -> String {
    let known = [
        ("PREMIUM_ACCOUNT_REQUIRED", tr("для этого нужен Telegram Premium", "this needs Telegram Premium")),
        ("STORIES_TOO_MUCH", tr("слишком много активных историй", "too many active stories")),
        ("STORY_SEND_FLOOD_WEEKLY", tr("лимит историй на эту неделю исчерпан", "the weekly story limit is used up")),
        ("STORY_SEND_FLOOD_MONTHLY", tr("лимит историй на этот месяц исчерпан", "the monthly story limit is used up")),
        ("MEDIA_CAPTION_TOO_LONG", tr("подпись слишком длинная", "the caption is too long")),
        ("STORY_PERIOD_INVALID", tr("такой срок недоступен", "this duration is not available")),
    ];
    known.iter().find(|(code, _)| error.contains(code)).map_or_else(|| error.to_string(), |(_, text)| text.to_string())
}

fn privacy_rules(audience: Audience, users: Vec<tl::enums::InputUser>) -> Vec<tl::enums::InputPrivacyRule> {
    use tl::enums::InputPrivacyRule as R;
    vec![match audience {
        Audience::Everyone => R::InputPrivacyValueAllowAll,
        Audience::Contacts => R::InputPrivacyValueAllowContacts,
        Audience::CloseFriends => R::InputPrivacyValueAllowCloseFriends,
        Audience::Selected => tl::types::InputPrivacyValueAllowUsers { users }.into(),
    }]
}

/// Фото для истории: не больше 1080×1920, в JPEG, с учётом поворота из EXIF.
fn prepare_photo(path: &Path, to: &Path) -> anyhow::Result<()> {
    use image::ImageDecoder;
    let mut decoder = image::ImageReader::open(path)?.with_guessed_format()?.into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut picture = image::DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(orientation);
    if picture.width() > 1080 || picture.height() > 1920 {
        picture = picture.resize(1080, 1920, image::imageops::FilterType::Lanczos3);
    }
    picture.to_rgb8().save_with_format(to, image::ImageFormat::Jpeg)?;
    Ok(())
}

fn temp(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = crate::outgoing::temp_media();
    let _ = std::fs::create_dir_all(&dir);
    dir.join(format!("story-{}-{n}-{name}", std::process::id()))
}

async fn upload_photo(client: &Client, path: PathBuf) -> anyhow::Result<tl::enums::InputMedia> {
    let ready = temp("photo.jpg");
    let to = ready.clone();
    tokio::task::spawn_blocking(move || prepare_photo(&path, &to)).await??;
    let file = client.upload_file(&ready).await;
    let _ = std::fs::remove_file(ready);
    Ok(tl::types::InputMediaUploadedPhoto { spoiler: false, live_photo: false, file: file?.raw, stickers: None, ttl_seconds: None, video: None }.into())
}

async fn upload_video(client: &Client, path: PathBuf) -> anyhow::Result<tl::enums::InputMedia> {
    anyhow::ensure!(
        std::fs::metadata(&path)?.len() <= MAX_BYTES as u64,
        tr("видео больше 100 МБ", "the video is over 100 MB")
    );
    let cover = temp("cover.jpg");
    let (from, to) = (path.clone(), cover.clone());
    let (w, h, duration) = tokio::task::spawn_blocking(move || crate::video::probe(&from, &to)).await??;
    let thumb = client.upload_file(&cover).await;
    let _ = std::fs::remove_file(cover);
    anyhow::ensure!(
        duration.as_secs() <= MAX_SECONDS,
        tr("видео длиннее 60 секунд", "the video is longer than 60 seconds")
    );
    let attribute = grammers_client::media::Attribute::Video { round_message: false, supports_streaming: true, duration, w, h };
    Ok(tl::types::InputMediaUploadedDocument {
        nosound_video: false,
        force_file: false,
        spoiler: false,
        file: client.upload_file(&path).await?.raw,
        thumb: Some(thumb?.raw),
        mime_type: mime_guess::from_path(&path).first_or_octet_stream().essence_str().to_string(),
        attributes: vec![attribute.into()],
        stickers: None,
        ttl_seconds: None,
        video_cover: None,
        video_timestamp: None,
    }
    .into())
}

async fn post(client: &Client, draft: Draft) -> anyhow::Result<()> {
    let video = Draft::video(&draft.path).ok_or_else(|| anyhow::anyhow!(tr("нужно фото или видео", "a photo or a video is needed")))?;
    let users = match draft.audience {
        Audience::Selected => draft.users.iter().map(|id| super::groups::person(*id).map(Into::into)).collect::<anyhow::Result<Vec<_>>>()?,
        _ => Vec::new(),
    };
    anyhow::ensure!(
        draft.audience != Audience::Selected || !users.is_empty(),
        tr("не выбрано, кому показать", "nobody is selected")
    );
    // Сначала спрашиваем, можно ли: чтобы не загружать файл впустую.
    client.invoke(&tl::functions::stories::CanSendStory { peer: tl::enums::InputPeer::PeerSelf }).await?;
    let media = if video { upload_video(client, draft.path).await? } else { upload_photo(client, draft.path).await? };
    let random_id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos() as i64;
    client
        .invoke(&tl::functions::stories::SendStory {
            pinned: draft.pinned,
            noforwards: draft.protect,
            fwd_modified: false,
            peer: tl::enums::InputPeer::PeerSelf,
            media,
            media_areas: None,
            caption: (!draft.caption.is_empty()).then_some(draft.caption),
            entities: None,
            privacy_rules: privacy_rules(draft.audience, users),
            random_id,
            period: Some((draft.hours * 3600) as i32),
            fwd_from_id: None,
            fwd_from_story: None,
            albums: None,
            music: None,
        })
        .await?;
    Ok(())
}

/// Обычное сообщение в личный чат, привязанное к истории.
async fn reply(client: &Client, peer: tl::enums::InputPeer, story_id: i32, text: String) -> anyhow::Result<()> {
    let random_id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos() as i64;
    client
        .invoke(&tl::functions::messages::SendMessage {
            no_webpage: false,
            silent: false,
            background: false,
            clear_draft: false,
            noforwards: false,
            update_stickersets_order: false,
            invert_media: false,
            allow_paid_floodskip: false,
            peer: peer.clone(),
            reply_to: Some(tl::types::InputReplyToStory { peer, story_id }.into()),
            message: text,
            random_id,
            reply_markup: None,
            entities: None,
            schedule_date: None,
            schedule_repeat_period: None,
            send_as: None,
            quick_reply_shortcut: None,
            effect: None,
            allow_paid_stars: None,
            suggested_post: None,
            rich_message: None,
        })
        .await?;
    Ok(())
}

async fn media(client: &Client, refs: &Refs, peer: i64, id: i32) -> anyhow::Result<(Story, PathBuf)> {
    // Подробности спрашиваем всегда: ссылки на файлы устаревают. Просмотром это не считается.
    let request = tl::functions::stories::GetStoriesById { peer: input(refs, peer)?, id: vec![id] };
    let tl::enums::stories::Stories::Stories(x) = client.invoke(&request).await?;
    let gone = || anyhow::anyhow!(tr("история удалена", "the story was deleted"));
    let found = x.stories.iter().find_map(|s| story(peer, s).filter(|s| s.id == id)).ok_or_else(gone)?;
    let raw = FILES.lock().ok().and_then(|f| f.get(&(peer, id)).cloned()).ok_or_else(gone)?;
    let dir = super::previews().map(|p| p.dir.clone()).ok_or_else(gone)?;
    let path = dir.join(format!("story_{peer}_{id}.{}", if found.video { "mp4" } else { "jpg" }));
    if !path.exists() {
        download(client, Media::from_raw(raw), &path).await?;
    }
    Ok((found, path))
}

/// Картинка для сетки в профиле: само фото или обложка видео.
async fn thumb(client: &Client, peer: i64, id: i32) -> anyhow::Result<PathBuf> {
    use grammers_client::media::PhotoSize as S;
    let gone = || anyhow::anyhow!("no thumbnail");
    let raw = FILES.lock().ok().and_then(|f| f.get(&(peer, id)).cloned()).ok_or_else(gone)?;
    let dir = super::previews().map(|p| p.dir.clone()).ok_or_else(gone)?;
    match Media::from_raw(raw) {
        Some(Media::Document(d)) => {
            let path = dir.join(format!("story_{peer}_{id}_thumb.jpg"));
            if !path.exists() {
                let size = d.thumbs().into_iter().filter(|s| matches!(s, S::Size(_) | S::Progressive(_) | S::Cached(_))).max_by_key(|s| s.size()).ok_or_else(gone)?;
                let part = path.with_extension("part");
                super::save_sealed(client, &size, &part).await?;
                std::fs::rename(&part, &path)?;
            }
            Ok(path)
        }
        media => {
            let path = dir.join(format!("story_{peer}_{id}.jpg"));
            if !path.exists() {
                download(client, media, &path).await?;
            }
            Ok(path)
        }
    }
}

async fn download(client: &Client, media: Option<Media>, path: &Path) -> anyhow::Result<()> {
    let unsupported = || anyhow::anyhow!(tr("такую историю показать не получается", "this story cannot be shown"));
    let part = path.with_extension("part");
    match media {
        Some(Media::Photo(p)) => super::save_sealed(client, &p, &part).await?,
        Some(Media::Document(d)) if d.size().is_some_and(|s| s <= MAX_BYTES) => super::save_sealed(client, &d, &part).await?,
        _ => return Err(unsupported()),
    }
    std::fs::rename(&part, path)?;
    Ok(())
}

/// Новая, удалённая или прочитанная на другом устройстве история.
pub fn event(update: &tl::enums::Update) -> Option<Event> {
    use tl::enums::Update as U;
    Some(Event::Stories(match update {
        U::Story(x) => Reply::Changed { peer: dialog_id(&x.peer) },
        U::ReadStories(x) => Reply::Read { peer: dialog_id(&x.peer), max_id: x.max_id },
        _ => return None,
    }))
}

#[cfg(test)]
mod tests {
    use super::{Audience, prepare_photo, privacy_rules, seen_request, tl, viewed_request};

    #[test]
    fn each_audience_allows_exactly_its_own_people() {
        use tl::enums::InputPrivacyRule as R;
        assert_eq!(privacy_rules(Audience::Everyone, Vec::new()), [R::InputPrivacyValueAllowAll]);
        assert_eq!(privacy_rules(Audience::Contacts, Vec::new()), [R::InputPrivacyValueAllowContacts]);
        assert_eq!(privacy_rules(Audience::CloseFriends, Vec::new()), [R::InputPrivacyValueAllowCloseFriends]);
        let users = vec![tl::enums::InputUser::UserSelf];
        assert_eq!(privacy_rules(Audience::Selected, users.clone()), [tl::types::InputPrivacyValueAllowUsers { users }.into()]);
    }

    #[test]
    fn a_big_photo_is_shrunk_to_story_size() {
        let dir = std::env::temp_dir();
        let (from, to) = (dir.join(format!("ciel-story-{}.png", std::process::id())), dir.join(format!("ciel-story-{}.jpg", std::process::id())));
        image::RgbImage::new(3000, 2000).save(&from).unwrap();
        prepare_photo(&from, &to).unwrap();
        assert_eq!(image::image_dimensions(&to).unwrap(), (1080, 720));
        let _ = (std::fs::remove_file(from), std::fs::remove_file(to));
    }

    #[test]
    fn no_view_leaves_the_computer_in_ghost_mode() {
        let peer = || tl::enums::InputPeer::PeerSelf;
        assert!(viewed_request(true, false, peer(), 5).is_none());
        assert!(viewed_request(false, true, peer(), 5).is_none());
        assert_eq!(viewed_request(false, false, peer(), 5).map(|r| r.id), Some(vec![5]));
        assert!(seen_request(true, false, peer(), 5).is_none());
        assert!(seen_request(false, true, peer(), 5).is_none());
        assert_eq!(seen_request(false, false, peer(), 5).map(|r| r.max_id), Some(5));
    }
}
