//! Создание групп и каналов и управление участниками.

use crate::lang::tr;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use anyhow::Context as _;
use grammers_client::{Client, tl};
use grammers_session::types::{PeerAuth, PeerId, PeerKind, PeerRef};

use super::{Refs, Tx};
use crate::{
    groups::{Kind, Me, Member, Members, Person, Rank, Reply, Request, Rights, Target},
    model::{Chat, ChatKind, Event},
};

/// Люди, которых Telegram прислал за этот запуск: без ключа доступа к ним не обратиться.
fn people() -> MutexGuard<'static, HashMap<i64, PeerRef>> {
    static PEOPLE: std::sync::OnceLock<Mutex<HashMap<i64, PeerRef>>> = std::sync::OnceLock::new();
    PEOPLE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn reset() {
    people().clear();
}

pub(super) fn remember(user: tl::enums::User) -> Option<(Person, bool)> {
    let tl::enums::User::User(u) = user else { return None };
    let id = PeerId::user(u.id)?;
    let auth = PeerAuth::from_hash(u.access_hash.unwrap_or(0));
    people().insert(u.id, PeerRef { id, auth });
    let name = [u.first_name.unwrap_or_default(), u.last_name.unwrap_or_default()].join(" ").trim().to_string();
    let name = if u.deleted || name.is_empty() { tr("Удалённый аккаунт", "Deleted account").to_string() } else { name };
    Some((Person { id: u.id, name }, u.is_self))
}

/// Фото всех контактов, а не только тех, с кем есть переписка.
fn want_photos(client: &Client, tx: &Tx, users: &[tl::enums::User]) {
    let Some(mut avatars) = super::data().map(|d| super::Avatars::new(&d)) else { return };
    for raw in users {
        let tl::enums::User::User(u) = raw else { continue };
        if u.is_self || !matches!(u.photo, Some(tl::enums::UserProfilePhoto::Photo(_))) {
            continue;
        }
        let user = grammers_client::peer::User::from_raw(client, raw.clone());
        avatars.want(client, tx, u.id, &grammers_client::peer::Peer::User(user));
    }
}

/// Участники группы для подсказок по «@»: не больше двухсот.
pub(super) async fn mentions(client: &Client, tx: &Tx, chat: i64, peer: PeerRef) -> anyhow::Result<()> {
    let mut found = client.iter_participants(peer);
    let (mut list, mut raw) = (Vec::new(), Vec::new());
    while let Some(p) = found.next().await? {
        if let tl::enums::User::User(u) = &p.user.raw {
            if !u.is_self && !u.deleted {
                list.push(crate::model::Mention { id: u.id, name: p.user.full_name(), username: p.user.username().unwrap_or_default().to_string() });
                raw.push(p.user.raw.clone());
            }
        }
        if list.len() >= 200 {
            break;
        }
    }
    want_photos(client, tx, &raw);
    let _ = tx.send(Event::Mentions { chat, list }).await;
    Ok(())
}

pub(super) fn person(id: i64) -> anyhow::Result<PeerRef> {
    people().get(&id).copied().context(tr("человек не найден, откройте список ещё раз", "person not found, open the list again"))
}

pub(super) async fn run(client: Client, tx: Tx, refs: Refs, request: Request) -> bool {
    let chat = match &request {
        Request::Contacts | Request::Create { .. } | Request::Open { .. } => None,
        Request::Members { chat }
        | Request::Add { chat, .. }
        | Request::Remove { chat, .. }
        | Request::Admin { chat, .. }
        | Request::Leave { chat } => Some(*chat),
    };
    // Список чатов перечитывают только после того, что его меняет.
    let changes = matches!(request, Request::Create { .. } | Request::Leave { .. });
    match handle(&client, &tx, &refs, request).await {
        Ok(reply) => {
            let _ = tx.send(Event::Group(reply)).await;
            changes
        }
        Err(e) => {
            let _ = tx.send(Event::Group(Reply::Failed { chat, error: explain(&e.to_string()) })).await;
            false
        }
    }
}

/// Частые отказы Telegram по-человечески.
pub(super) fn explain(error: &str) -> String {
    let known = [
        ("USERS_TOO_FEW", tr("в группу нужно добавить хотя бы одного человека", "add at least one person to the group")),
        ("USER_PRIVACY_RESTRICTED", tr("настройки приватности этого человека не дают его добавить", "this person's privacy settings do not allow adding them")),
        ("USER_NOT_MUTUAL_CONTACT", tr("добавить можно только того, у кого вы тоже в контактах", "you can only add people who have you in their contacts")),
        ("CHAT_ADMIN_REQUIRED", tr("у вас нет прав на это действие", "you have no permission to do this")),
        ("RIGHT_FORBIDDEN", tr("у вас нет права выдать такие полномочия", "you have no permission to grant these rights")),
        ("CHANNELS_TOO_MUCH", tr("вы состоите в слишком большом числе групп и каналов", "you are in too many groups and channels")),
        ("USER_CHANNELS_TOO_MUCH", tr("этот человек состоит в слишком большом числе групп и каналов", "this person is in too many groups and channels")),
        ("FLOOD_WAIT", tr("Telegram просит подождать: слишком много запросов", "Telegram asks to wait: too many requests")),
    ];
    known.iter().find(|(code, _)| error.contains(code)).map_or_else(|| error.to_string(), |(_, text)| text.to_string())
}

async fn handle(client: &Client, tx: &Tx, refs: &Refs, request: Request) -> anyhow::Result<Reply> {
    let peer = |chat: i64| refs.lock().ok().and_then(|r| r.get(&chat).copied()).context(tr("чат не найден", "chat not found"));
    Ok(match request {
        Request::Contacts => {
            let found = client.invoke(&tl::functions::contacts::GetContacts { hash: 0 }).await?;
            let tl::enums::contacts::Contacts::Contacts(found) = found else { return Ok(Reply::Contacts(Vec::new())) };
            want_photos(client, tx, &found.users);
            let mut list: Vec<Person> = found.users.into_iter().filter_map(remember).filter(|(_, me)| !me).map(|(p, _)| p).collect();
            list.sort_by_key(|p| p.name.to_lowercase());
            Reply::Contacts(list)
        }
        Request::Open { user, name } => {
            let found = person(user)?;
            if let Ok(mut r) = refs.lock() {
                r.entry(user).or_insert(found);
            }
            Reply::Opened { chat: contact_chat(user, name) }
        }
        Request::Create { channel, title, photo, members } => create(client, refs, channel, title, photo, members).await?,
        Request::Members { chat } => list(client, chat, peer(chat)?, None).await?,
        Request::Add { chat, users } => {
            let peer = peer(chat)?;
            let missed = add(client, peer, &users).await?;
            list(client, chat, peer, missed_note(missed)).await?
        }
        Request::Remove { chat, user } => {
            let peer = peer(chat)?;
            client.kick_participant(peer, person(user)?).await?;
            list(client, chat, peer, None).await?
        }
        Request::Admin { chat, user, on } => {
            let peer = peer(chat)?;
            set_admin(client, peer, person(user)?, on).await?;
            list(client, chat, peer, None).await?
        }
        Request::Leave { chat } => {
            let peer = peer(chat)?;
            match peer.id.kind() {
                PeerKind::Channel => {
                    client.invoke(&tl::functions::channels::LeaveChannel { channel: peer.into() }).await?;
                }
                _ => {
                    client
                        .invoke(&tl::functions::messages::DeleteChatUser {
                            revoke_history: false,
                            chat_id: peer.id.bare_id().context(tr("чат не найден", "chat not found"))?,
                            user_id: tl::enums::InputUser::UserSelf,
                        })
                        .await?;
                }
            }
            Reply::Left { chat }
        }
    })
}

fn missed_note(missed: usize) -> Option<String> {
    (missed > 0).then(|| tf!("Не добавлено: {missed}. Мешают настройки приватности — отправьте им ссылку-приглашение.", "Not added: {missed}. Their privacy settings forbid it, send them an invite link."))
}

/// Добавляет людей и отдаёт число тех, кого Telegram пропустил.
async fn add(client: &Client, chat: PeerRef, users: &[i64]) -> anyhow::Result<usize> {
    let users = users.iter().map(|id| person(*id)).collect::<anyhow::Result<Vec<_>>>()?;
    if users.is_empty() {
        return Ok(0);
    }
    let missed = |invited: tl::enums::messages::InvitedUsers| {
        let tl::enums::messages::InvitedUsers::Users(i) = invited;
        i.missing_invitees.len()
    };
    Ok(match chat.id.kind() {
        PeerKind::Channel => missed(
            client
                .invoke(&tl::functions::channels::InviteToChannel {
                    channel: chat.into(),
                    users: users.into_iter().map(Into::into).collect(),
                })
                .await?,
        ),
        _ => {
            let chat_id = chat.id.bare_id().context(tr("чат не найден", "chat not found"))?;
            let mut count = 0;
            for user in users {
                // Старая переписка новому участнику не показывается.
                let request = tl::functions::messages::AddChatUser { chat_id, user_id: user.into(), fwd_limit: 0 };
                count += missed(client.invoke(&request).await?);
            }
            count
        }
    })
}

/// Картинка для группы: только JPEG или PNG разумного размера.
pub(super) fn check_photo(path: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(std::fs::metadata(path)?.len() <= 10 << 20, tr("фото больше 10 МБ", "the photo is larger than 10 MB"));
    let format = image::ImageReader::open(path)?.with_guessed_format()?.format();
    anyhow::ensure!(matches!(format, Some(image::ImageFormat::Jpeg | image::ImageFormat::Png)), tr("нужна картинка JPEG или PNG", "a JPEG or PNG picture is required"));
    Ok(())
}

pub(super) async fn set_photo(client: &Client, chat: PeerRef, path: &Path) -> anyhow::Result<()> {
    let file = client.upload_file(path).await?.raw;
    let photo = tl::types::InputChatUploadedPhoto { file: Some(file), video: None, video_start_ts: None, video_emoji_markup: None }.into();
    match chat.id.kind() {
        PeerKind::Channel => {
            client.invoke(&tl::functions::channels::EditPhoto { channel: chat.into(), photo }).await?;
        }
        _ => {
            let chat_id = chat.id.bare_id().context(tr("чат не найден", "chat not found"))?;
            client.invoke(&tl::functions::messages::EditChatPhoto { chat_id, photo }).await?;
        }
    }
    Ok(())
}

/// Только что созданный чат из ответа Telegram.
fn created(updates: tl::enums::Updates) -> Option<PeerRef> {
    let chats = match updates {
        tl::enums::Updates::Updates(u) => u.chats,
        tl::enums::Updates::Combined(u) => u.chats,
        _ => return None,
    };
    chats.into_iter().find_map(|chat| match chat {
        tl::enums::Chat::Chat(c) => Some(PeerRef { id: PeerId::chat(c.id)?, auth: PeerAuth::default() }),
        tl::enums::Chat::Channel(c) => Some(PeerRef { id: PeerId::channel(c.id)?, auth: PeerAuth::from_hash(c.access_hash?) }),
        _ => None,
    })
}

async fn create(
    client: &Client,
    refs: &Refs,
    channel: bool,
    title: String,
    photo: Option<PathBuf>,
    members: Vec<i64>,
) -> anyhow::Result<Reply> {
    // Всё, что может не получиться без сети, проверяется до создания.
    if let Some(path) = &photo {
        check_photo(path)?;
    }
    let mut notes = Vec::new();
    let peer = if channel {
        let request = tl::functions::channels::CreateChannel {
            broadcast: true,
            megagroup: false,
            for_import: false,
            forum: false,
            title: title.clone(),
            about: String::new(),
            geo_point: None,
            address: None,
            ttl_period: None,
        };
        created(client.invoke(&request).await?)
    } else {
        let users = members.iter().map(|id| person(*id).map(Into::into)).collect::<anyhow::Result<Vec<_>>>()?;
        let request = tl::functions::messages::CreateChat { users, title: title.clone(), ttl_period: None };
        let tl::enums::messages::InvitedUsers::Users(i) = client.invoke(&request).await?;
        notes.extend(missed_note(i.missing_invitees.len()));
        created(i.updates)
    };
    let peer = peer.context(tr("чат создан, но Telegram не прислал его: он появится в списке чуть позже", "the chat was created, but Telegram did not return it: it will appear in the list shortly"))?;
    let id = peer.id.bot_api_dialog_id_unchecked();
    if let Ok(mut r) = refs.lock() {
        r.insert(id, peer);
    }
    // Чат уже есть: дальнейшие неудачи не должны выглядеть так, будто его надо создавать снова.
    if channel {
        match add(client, peer, &members).await {
            Ok(missed) => notes.extend(missed_note(missed)),
            Err(e) => notes.push(tf!("Участники не добавлены: {}", "Members not added: {}", explain(&e.to_string()))),
        }
    }
    if let Some(path) = &photo {
        if let Err(e) = set_photo(client, peer, path).await {
            notes.push(tf!("Фото не установлено: {}", "Photo not set: {}", explain(&e.to_string())));
        }
    }
    let chat = new_chat(id, title, channel);
    Ok(Reply::Created { chat, note: (!notes.is_empty()).then(|| notes.join(" ")) })
}

/// Пустая переписка с контактом, которого нет в списке чатов.
fn contact_chat(id: i64, name: String) -> Chat {
    Chat { kind: ChatKind::Contact, last_date: 0, ..new_chat(id, name, false) }
}

/// Запись в списке чатов до того, как список перечитается.
pub(super) fn new_chat(id: i64, name: String, channel: bool) -> Chat {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    Chat {
        id,
        name,
        last_text: String::new(),
        last_date: now,
        unread: 0,
        top: 0,
        kind: if channel { ChatKind::Channel } else { ChatKind::Group },
        last_out: false, read_outbox: 0,
        username: String::new(),
        pinned: false,
        muted: false,
        archived: false,
        unread_mark: false,
        forum: false,
    }
}

/// То, что объект чата говорит обо мне.
struct Room {
    kind: Kind,
    me: Me,
    mine: Option<tl::types::ChatAdminRights>,
    left: bool,
}

fn room(chat: &tl::enums::Chat) -> Option<Room> {
    let (kind, owner, left, rights, banned) = match chat {
        tl::enums::Chat::Chat(c) => (Kind::Basic, c.creator, c.left, &c.admin_rights, &c.default_banned_rights),
        tl::enums::Chat::Channel(c) => {
            let kind = if c.broadcast { Kind::Channel } else { Kind::Supergroup };
            (kind, c.creator, c.left, &c.admin_rights, &c.default_banned_rights)
        }
        _ => return None,
    };
    let mine = rights.as_ref().map(|tl::enums::ChatAdminRights::Rights(r)| r.clone());
    let admin = mine.as_ref().map(|r| Rights { ban: r.ban_users, invite: r.invite_users, add_admins: r.add_admins });
    let members_may_invite = banned.as_ref().is_none_or(|tl::enums::ChatBannedRights::Rights(r)| !r.invite_users);
    Some(Room { kind, me: Me { owner, admin, members_may_invite }, mine, left })
}

pub(super) fn bare(id: &tl::enums::Chat) -> i64 {
    match id {
        tl::enums::Chat::Chat(c) => c.id,
        tl::enums::Chat::Channel(c) => c.id,
        _ => 0,
    }
}

/// Участник из ответа: кто, какой ранг, можно ли мне его менять и я ли его пригласил.
struct Raw {
    user: i64,
    rank: Rank,
    editable: bool,
    inviter: i64,
}

async fn list(client: &Client, chat: i64, peer: PeerRef, note: Option<String>) -> anyhow::Result<Reply> {
    let wanted = peer.id.bare_id().context(tr("чат не найден", "chat not found"))?;
    let (room, raw, users, total) = match peer.id.kind() {
        PeerKind::Channel => {
            let tl::enums::messages::ChatFull::Full(full) =
                client.invoke(&tl::functions::channels::GetFullChannel { channel: peer.into() }).await?;
            let room = full.chats.iter().find(|c| bare(c) == wanted).and_then(room).context(tr("чат недоступен", "chat unavailable"))?;
            let (visible, total) = match &full.full_chat {
                tl::enums::ChatFull::ChannelFull(c) => (c.can_view_participants, c.participants_count.unwrap_or(0)),
                _ => (false, 0),
            };
            let mut raw = Vec::new();
            let mut users = Vec::new();
            // Подписчиков канала видят только администраторы.
            if visible {
                let request = tl::functions::channels::GetParticipants {
                    channel: peer.into(),
                    filter: tl::enums::ChannelParticipantsFilter::ChannelParticipantsRecent,
                    offset: 0,
                    limit: 200,
                    hash: 0,
                };
                if let tl::enums::channels::ChannelParticipants::Participants(p) = client.invoke(&request).await? {
                    use tl::enums::ChannelParticipant as P;
                    users = p.users;
                    raw = p
                        .participants
                        .into_iter()
                        .filter_map(|p| {
                            let (user, rank, editable, inviter) = match p {
                                P::Participant(x) => (x.user_id, Rank::Member, false, 0),
                                P::ParticipantSelf(x) => (x.user_id, Rank::Member, false, x.inviter_id),
                                P::Creator(x) => (x.user_id, Rank::Owner, false, 0),
                                P::Admin(x) => (x.user_id, Rank::Admin, x.can_edit, x.inviter_id.unwrap_or(0)),
                                P::Banned(_) | P::Left(_) => return None,
                            };
                            Some(Raw { user, rank, editable, inviter })
                        })
                        .collect();
                }
            }
            (room, raw, users, total)
        }
        PeerKind::Chat => {
            let tl::enums::messages::ChatFull::Full(full) =
                client.invoke(&tl::functions::messages::GetFullChat { chat_id: wanted }).await?;
            let room = full.chats.iter().find(|c| bare(c) == wanted).and_then(room).context(tr("чат недоступен", "chat unavailable"))?;
            let tl::enums::ChatFull::Full(info) = full.full_chat else { anyhow::bail!(tr("чат недоступен", "chat unavailable")) };
            let raw: Vec<Raw> = match info.participants {
                tl::enums::ChatParticipants::Participants(p) => p
                    .participants
                    .into_iter()
                    .map(|p| {
                        use tl::enums::ChatParticipant as P;
                        let (user, rank, inviter) = match p {
                            P::Participant(x) => (x.user_id, Rank::Member, x.inviter_id),
                            P::Creator(x) => (x.user_id, Rank::Owner, 0),
                            P::Admin(x) => (x.user_id, Rank::Admin, x.inviter_id),
                        };
                        Raw { user, rank, editable: false, inviter }
                    })
                    .collect(),
                tl::enums::ChatParticipants::Forbidden(_) => Vec::new(),
            };
            let total = raw.len() as i32;
            (room, raw, full.users, total)
        }
        PeerKind::User => anyhow::bail!(tr("это личный чат", "this is a private chat")),
    };
    let known: HashMap<i64, (Person, bool)> = users.into_iter().filter_map(remember).map(|(p, me)| (p.id, (p, me))).collect();
    let my_id = known.values().find(|(_, me)| *me).map_or(0, |(p, _)| p.id);
    let list = raw
        .into_iter()
        .filter_map(|r| {
            let (person, is_me) = known.get(&r.user)?.clone();
            let target = Target { is_me, rank: r.rank, editable: r.editable, invited_by_me: r.inviter == my_id && my_id != 0 };
            Some(Member {
                person,
                rank: r.rank,
                is_me,
                can_remove: room.me.can_remove(room.kind, target),
                can_change_admin: room.me.can_change_admin(room.kind, target),
            })
        })
        .collect::<Vec<_>>();
    let total = total.max(list.len() as i32);
    let members = Members {
        kind: room.kind,
        list,
        total,
        can_add: !room.left && room.me.can_add(room.kind),
        can_leave: !room.left,
        owner: room.me.owner,
    };
    Ok(Reply::Members { chat, members, note })
}

/// Какие полномочия получает новый администратор. Назначать других администраторов он не сможет,
/// и выдать больше, чем есть у меня самого (если я не владелец), тоже нельзя.
fn admin_rights(channel: bool, mine: Option<&tl::types::ChatAdminRights>) -> tl::types::ChatAdminRights {
    let may = |f: fn(&tl::types::ChatAdminRights) -> bool| mine.is_none_or(f);
    tl::types::ChatAdminRights {
        change_info: may(|r| r.change_info),
        post_messages: channel && may(|r| r.post_messages),
        edit_messages: channel && may(|r| r.edit_messages),
        delete_messages: may(|r| r.delete_messages),
        ban_users: may(|r| r.ban_users),
        invite_users: may(|r| r.invite_users),
        pin_messages: !channel && may(|r| r.pin_messages),
        manage_call: may(|r| r.manage_call),
        other: true,
        add_admins: false,
        anonymous: false,
        manage_topics: false,
        post_stories: false,
        edit_stories: false,
        delete_stories: false,
        manage_direct_messages: false,
        manage_ranks: false,
        manage_linked_peers: false,
        manage_welcome_messages: false,
    }
}

async fn set_admin(client: &Client, chat: PeerRef, user: PeerRef, on: bool) -> anyhow::Result<()> {
    if chat.id.kind() != PeerKind::Channel {
        let chat_id = chat.id.bare_id().context(tr("чат не найден", "chat not found"))?;
        client.invoke(&tl::functions::messages::EditChatAdmin { chat_id, user_id: user.into(), is_admin: on }).await?;
        return Ok(());
    }
    let wanted = chat.id.bare_id().context(tr("чат не найден", "chat not found"))?;
    let tl::enums::messages::ChatFull::Full(full) =
        client.invoke(&tl::functions::channels::GetFullChannel { channel: chat.into() }).await?;
    let room = full.chats.iter().find(|c| bare(c) == wanted).and_then(room).context(tr("чат недоступен", "chat unavailable"))?;
    let rights = if on {
        let mine = if room.me.owner { None } else { Some(room.mine.context(tr("у вас нет прав на это действие", "you have no permission to do this"))?) };
        admin_rights(room.kind == Kind::Channel, mine.as_ref())
    } else {
        // Пустой набор прав снимает администратора.
        let none = tl::types::ChatAdminRights { other: false, ..admin_rights(false, None) };
        tl::types::ChatAdminRights {
            change_info: false,
            delete_messages: false,
            ban_users: false,
            invite_users: false,
            pin_messages: false,
            manage_call: false,
            ..none
        }
    };
    client
        .invoke(&tl::functions::channels::EditAdmin { channel: chat.into(), user_id: user.into(), admin_rights: rights.into(), rank: None })
        .await?;
    Ok(())
}

/// Демо-режим: те же ответы без Telegram.
pub(super) struct Demo {
    chats: Vec<Chat>,
    rooms: HashMap<i64, (Kind, Me, Vec<(Person, Rank, bool)>)>,
}

impl Demo {
    pub fn new(chats: &[Chat]) -> Self {
        Self { chats: chats.to_vec(), rooms: HashMap::new() }
    }

    fn contacts() -> Vec<Person> {
        let names = ["Анна", "Борис", "Вера", "Глеб", "Дарья", "Егор", "Мама", "Саша"];
        names.iter().enumerate().map(|(i, n)| Person { id: 100 + i as i64, name: n.to_string() }).collect()
    }

    fn members(&mut self, chat: i64) -> Members {
        // Чат 2 — моя группа; в остальных я администратор без права назначать других.
        let (kind, me, list) = self.rooms.entry(chat).or_insert_with(|| {
            let c = Self::contacts();
            let owner = chat == 2;
            let rights = Rights { ban: true, invite: true, add_admins: false };
            let list = vec![
                (Person { id: 1, name: "Я".into() }, if owner { Rank::Owner } else { Rank::Admin }, true),
                (c[0].clone(), if owner { Rank::Admin } else { Rank::Owner }, false),
                (c[1].clone(), Rank::Member, false),
                (c[2].clone(), Rank::Member, false),
            ];
            let kind = if owner { Kind::Basic } else { Kind::Supergroup };
            (kind, Me { owner, admin: (!owner).then_some(rights), members_may_invite: true }, list)
        });
        let list: Vec<Member> = list
            .iter()
            .map(|(person, rank, is_me)| {
                let t = Target { is_me: *is_me, rank: *rank, editable: false, invited_by_me: false };
                Member {
                    person: person.clone(),
                    rank: *rank,
                    is_me: *is_me,
                    can_remove: me.can_remove(*kind, t),
                    can_change_admin: me.can_change_admin(*kind, t),
                }
            })
            .collect();
        Members { kind: *kind, total: list.len() as i32, list, can_add: me.can_add(*kind), can_leave: true, owner: me.owner }
    }

    fn reply(&mut self, chat: i64) -> Reply {
        Reply::Members { chat, members: self.members(chat), note: None }
    }

    pub fn handle(&mut self, request: Request) -> Reply {
        match request {
            Request::Contacts => Reply::Contacts(Self::contacts()),
            Request::Open { user, name } => {
                let known = self.chats.iter().find(|c| c.name == name).cloned();
                Reply::Opened { chat: known.unwrap_or_else(|| contact_chat(user, name)) }
            }
            Request::Create { channel, title, photo, members } => {
                if let Some(Err(e)) = photo.as_deref().map(check_photo) {
                    return Reply::Failed { chat: None, error: e.to_string() };
                }
                let id = 1000 + self.chats.len() as i64;
                let chat = new_chat(id, title, channel);
                self.chats.push(chat.clone());
                let mut list = vec![(Person { id: 1, name: "Я".into() }, Rank::Owner, true)];
                list.extend(Self::contacts().into_iter().filter(|p| members.contains(&p.id)).map(|p| (p, Rank::Member, false)));
                let kind = if channel { Kind::Channel } else { Kind::Basic };
                self.rooms.insert(id, (kind, Me { owner: true, ..Default::default() }, list));
                Reply::Created { chat, note: None }
            }
            Request::Members { chat } => self.reply(chat),
            Request::Add { chat, users } => {
                self.members(chat);
                if let Some((_, _, list)) = self.rooms.get_mut(&chat) {
                    let new = Self::contacts().into_iter().filter(|p| users.contains(&p.id));
                    for p in new {
                        if !list.iter().any(|(x, ..)| x.id == p.id) {
                            list.push((p, Rank::Member, false));
                        }
                    }
                }
                self.reply(chat)
            }
            Request::Remove { chat, user } => {
                if let Some((_, _, list)) = self.rooms.get_mut(&chat) {
                    list.retain(|(p, ..)| p.id != user);
                }
                self.reply(chat)
            }
            Request::Admin { chat, user, on } => {
                if let Some((_, _, list)) = self.rooms.get_mut(&chat) {
                    for (p, rank, _) in list.iter_mut() {
                        if p.id == user {
                            *rank = if on { Rank::Admin } else { Rank::Member };
                        }
                    }
                }
                self.reply(chat)
            }
            Request::Leave { chat } => Reply::Left { chat },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Demo, Kind, Reply, Request, admin_rights, check_photo, explain};

    #[test]
    fn a_new_admin_gets_no_more_than_the_promoter_has() {
        let owner = admin_rights(false, None);
        assert!(owner.ban_users && owner.pin_messages && !owner.add_admins && !owner.post_messages);
        assert!(admin_rights(true, None).post_messages);
        let mut mine = admin_rights(false, None);
        mine.ban_users = false;
        let given = admin_rights(false, Some(&mine));
        assert!(!given.ban_users && given.invite_users);
    }

    #[test]
    fn bad_photos_are_refused_before_anything_is_created() {
        let path = std::env::temp_dir().join(format!("ciel-test-photo-{}", std::process::id()));
        std::fs::write(&path, b"GIF89a\x01\x00\x01\x00").unwrap();
        assert!(check_photo(&path).is_err());
        image::RgbImage::new(4, 4).save_with_format(&path, image::ImageFormat::Png).unwrap();
        assert!(check_photo(&path).is_ok());
        std::fs::write(&path, vec![0u8; 11 << 20]).unwrap();
        assert!(check_photo(&path).is_err());
        let _ = std::fs::remove_file(path);
        assert_eq!(explain("rpc error 400: USERS_TOO_FEW"), "в группу нужно добавить хотя бы одного человека");
    }

    #[test]
    fn demo_creates_a_group_with_the_chosen_people() {
        let mut demo = Demo::new(&[]);
        let request = Request::Create { channel: false, title: "Дача".into(), photo: None, members: vec![101, 103] };
        let Reply::Created { chat, .. } = demo.handle(request) else { panic!() };
        let Reply::Members { members, .. } = demo.handle(Request::Members { chat: chat.id }) else { panic!() };
        assert_eq!((members.kind, members.total, members.owner), (Kind::Basic, 3, true));
        let Reply::Members { members, .. } = demo.handle(Request::Remove { chat: chat.id, user: 101 }) else { panic!() };
        assert_eq!(members.total, 2);
    }
}
