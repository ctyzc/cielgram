//! Настройки группы и канала в Telegram и те же ответы для демо-режима.

use std::{
    collections::HashMap,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::Context as _;
use grammers_client::{Client, tl};
use grammers_session::types::{PeerAuth, PeerId, PeerKind, PeerRef};

use super::{Refs, Tx, groups};
use crate::{
    groups::{Kind, Person},
    lang::tr,
    manage::{Admin, Info, Link, LinkForm, Mine, Reactions, Reply, Request, Restricted, admin, allow},
    model::{Chat, ChatKind, Event},
};

/// Что перечитать после изменения: и после удачи, и после отказа на экране должно быть то, что на сервере.
fn refresh(request: &Request) -> Vec<Request> {
    use Request as R;
    match request {
        R::SetInfo { .. } | R::SetPhoto(_) | R::SetUsername(_) | R::SetPermissions { .. } | R::SetReactions(_) | R::SetTopics(_) => vec![R::Load],
        R::CreateLink(_) | R::EditLink { .. } | R::RevokeLink(_) | R::DeleteLink(_) => vec![R::Links],
        R::AnswerJoin { .. } => vec![R::JoinRequests, R::Load],
        R::SetAdmin { .. } => vec![R::Admins],
        R::Restrict { .. } | R::Ban { .. } | R::Unban { .. } => vec![R::Restrictions],
        // Удались эти два — перечитывать прежний чат уже незачем, поэтому только после отказа.
        R::Upgrade | R::Delete => vec![R::Load],
        R::Load | R::Links | R::JoinRequests | R::Admins | R::Restrictions => Vec::new(),
    }
}

/// `true` — список чатов надо перечитать.
pub(super) async fn run(client: Client, tx: Tx, refs: Refs, chat: i64, request: Request) -> bool {
    let send = async |reply: Reply| {
        let _ = tx.send(Event::Manage { chat, reply }).await;
    };
    let Some(peer) = refs.lock().ok().and_then(|r| r.get(&chat).copied()) else {
        send(Reply::Failed(tr("чат не найден", "chat not found").into())).await;
        return false;
    };
    let mut changed = false;
    // Сразу после сохранения Telegram ещё отдаёт прежний список исключений.
    let mut restricted = None;
    let reads = if matches!(request, Request::Upgrade | Request::Delete) {
        let reads = refresh(&request);
        let done = match request {
            Request::Upgrade => upgrade(&client, &refs, peer).await.map(Reply::Upgraded),
            _ => delete(&client, peer).await.map(|()| Reply::Deleted),
        };
        match done {
            Ok(reply) => {
                send(reply).await;
                return true;
            }
            Err(e) => send(Reply::Failed(explain(&e.to_string()))).await,
        }
        reads
    } else if request.reads() {
        vec![request]
    } else {
        let reads = refresh(&request);
        let changes = request.changes_list();
        let restrict = match &request {
            Request::Restrict { user, allowed } => Some((*user, *allowed)),
            _ => None,
        };
        match change(&client, peer, request).await {
            Ok(()) => {
                restricted = restrict;
                changed = changes;
                send(Reply::Done).await;
            }
            // «Ничего не изменилось» — не ошибка.
            Err(e) if e.to_string().contains("_NOT_MODIFIED") => send(Reply::Done).await,
            Err(e) => send(Reply::Failed(explain(&e.to_string()))).await,
        }
        reads
    };
    for request in reads {
        match read(&client, peer, request).await {
            Ok(mut reply) => {
                if let (Some((user, allowed)), Reply::Restrictions { list, others }) = (restricted, &mut reply) {
                    apply_restriction(list, others, user, allowed);
                }
                send(reply).await
            }
            Err(e) => send(Reply::Failed(explain(&e.to_string()))).await,
        }
    }
    changed
}

/// Вносит только что сохранённое исключение в прочитанный список.
fn apply_restriction(list: &mut Vec<Restricted>, others: &mut Vec<Person>, user: i64, allowed: u32) {
    let person = list.iter().map(|r| &r.person).chain(others.iter()).find(|p| p.id == user).cloned();
    let Some(person) = person else { return };
    list.retain(|r| r.person.id != user);
    others.retain(|p| p.id != user);
    if allowed == allow::ALL {
        others.push(person);
    } else {
        list.push(Restricted { person, banned: false, allowed });
    }
}

fn explain(error: &str) -> String {
    let known = [
        ("CHANNEL_TOO_LARGE", tr("такую большую группу или канал удаляет только поддержка Telegram", "a chat this large can only be deleted by Telegram support")),
        ("CHAT_ID_INVALID", tr("эта группа уже преобразована или удалена", "this group is already upgraded or deleted")),
        ("USERNAME_OCCUPIED", tr("это имя уже занято", "this username is taken")),
        ("USERNAME_INVALID", tr("такое имя не подходит", "this username is invalid")),
        ("USERNAME_PURCHASE_AVAILABLE", tr("это имя можно только купить на Fragment", "this username can only be bought on Fragment")),
        ("CHANNELS_ADMIN_PUBLIC_TOO_MUCH", tr("у вас слишком много публичных групп и каналов", "you have too many public groups and channels")),
        ("CHAT_ABOUT_TOO_LONG", tr("описание слишком длинное", "the description is too long")),
        ("CHAT_TITLE_EMPTY", tr("название не может быть пустым", "the name cannot be empty")),
        ("ADMINS_TOO_MUCH", tr("администраторов уже слишком много", "there are too many administrators")),
        ("ADMIN_RANK", tr("такая подпись администратора не подходит", "this admin title is not allowed")),
        ("USER_ADMIN_INVALID", tr("этого администратора назначили не вы: менять его нельзя", "you did not promote this administrator and cannot change them")),
        ("FRESH_CHANGE_ADMINS_FORBIDDEN", tr("с нового устройства менять администраторов можно не сразу", "a new session cannot change admins yet")),
        ("REACTIONS_TOO_MANY", tr("слишком много реакций", "too many reactions")),
        ("USER_NOT_PARTICIPANT", tr("этого человека уже нет в группе", "this person is no longer in the group")),
        ("HIDE_REQUESTER_MISSING", tr("этой заявки уже нет", "this request is gone")),
        ("INVITE_HASH_EXPIRED", tr("эта ссылка уже не действует", "this link is no longer valid")),
        ("CHAT_PUBLIC_REQUIRED", tr("это доступно только публичной группе", "only a public group can do this")),
        ("CHAT_DISCUSSION", tr("не получится: группа привязана к каналу как обсуждение", "not possible: the group is linked to a channel")),
    ];
    known.iter().find(|(code, _)| error.contains(code)).map_or_else(|| groups::explain(error), |(_, text)| text.to_string())
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn is_channel(peer: PeerRef) -> bool {
    peer.id.kind() == PeerKind::Channel
}

fn chat_id(peer: PeerRef) -> anyhow::Result<i64> {
    peer.id.bare_id().context(tr("чат не найден", "chat not found"))
}

fn admin_bits(tl::enums::ChatAdminRights::Rights(r): &tl::enums::ChatAdminRights) -> u32 {
    [
        (admin::CHANGE_INFO, r.change_info),
        (admin::POST, r.post_messages),
        (admin::EDIT, r.edit_messages),
        (admin::DELETE, r.delete_messages),
        (admin::BAN, r.ban_users),
        (admin::INVITE, r.invite_users),
        (admin::PIN, r.pin_messages),
        (admin::TOPICS, r.manage_topics),
        (admin::CALL, r.manage_call),
        (admin::STORIES, r.post_stories || r.edit_stories || r.delete_stories),
        (admin::ANONYMOUS, r.anonymous),
        (admin::ADD_ADMINS, r.add_admins),
    ]
    .into_iter()
    .filter(|(_, on)| *on)
    .fold(0, |all, (bit, _)| all | bit)
}

/// Накладывает выбранное на прежний набор: того, чего на экране нет, не трогает.
fn with_admin_bits(base: tl::types::ChatAdminRights, bits: u32) -> tl::types::ChatAdminRights {
    let on = |bit| bits & bit != 0;
    let stories = |was: bool| on(admin::STORIES) && (was || !(base.post_stories || base.edit_stories || base.delete_stories));
    tl::types::ChatAdminRights {
        change_info: on(admin::CHANGE_INFO),
        post_messages: on(admin::POST),
        edit_messages: on(admin::EDIT),
        delete_messages: on(admin::DELETE),
        ban_users: on(admin::BAN),
        invite_users: on(admin::INVITE),
        pin_messages: on(admin::PIN),
        manage_topics: on(admin::TOPICS),
        manage_call: on(admin::CALL),
        post_stories: stories(base.post_stories),
        edit_stories: stories(base.edit_stories),
        delete_stories: stories(base.delete_stories),
        anonymous: on(admin::ANONYMOUS),
        add_admins: on(admin::ADD_ADMINS),
        // Без единого права администратор остаётся администратором только с этим.
        other: true,
        ..base
    }
}

fn no_admin() -> tl::types::ChatAdminRights {
    tl::types::ChatAdminRights {
        change_info: false,
        post_messages: false,
        edit_messages: false,
        delete_messages: false,
        ban_users: false,
        invite_users: false,
        pin_messages: false,
        add_admins: false,
        anonymous: false,
        manage_call: false,
        other: false,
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

fn free() -> tl::types::ChatBannedRights {
    tl::types::ChatBannedRights {
        view_messages: false,
        send_messages: false,
        send_media: false,
        send_stickers: false,
        send_gifs: false,
        send_games: false,
        send_inline: false,
        embed_links: false,
        send_polls: false,
        change_info: false,
        invite_users: false,
        pin_messages: false,
        manage_topics: false,
        send_photos: false,
        send_videos: false,
        send_roundvideos: false,
        send_audios: false,
        send_voices: false,
        send_docs: false,
        send_plain: false,
        edit_rank: false,
        send_reactions: false,
        manage_linked_peers: false,
        until_date: 0,
    }
}

fn allowed_bits(r: &tl::types::ChatBannedRights) -> u32 {
    let media = r.send_messages || r.send_media;
    let banned = [
        (allow::TEXT, r.send_messages || r.send_plain),
        (allow::PHOTO, media || r.send_photos),
        (allow::VIDEO, media || r.send_videos),
        (allow::VOICE, media || r.send_voices),
        (allow::ROUND, media || r.send_roundvideos),
        (allow::MUSIC, media || r.send_audios),
        (allow::FILES, media || r.send_docs),
        (allow::STICKERS, r.send_messages || r.send_stickers || r.send_gifs),
        (allow::POLLS, r.send_messages || r.send_polls),
        (allow::LINKS, r.send_messages || r.embed_links),
        (allow::REACT, r.send_reactions),
        (allow::INVITE, r.invite_users),
        (allow::PIN, r.pin_messages),
        (allow::INFO, r.change_info),
        (allow::TOPICS, r.manage_topics),
    ];
    banned.into_iter().filter(|(_, b)| *b).fold(allow::ALL, |all, (bit, _)| all & !bit)
}

fn with_allowed(base: tl::types::ChatBannedRights, allowed: u32) -> tl::types::ChatBannedRights {
    let no = |bit| allowed & bit == 0;
    let media = [allow::PHOTO, allow::VIDEO, allow::VOICE, allow::ROUND, allow::MUSIC, allow::FILES];
    tl::types::ChatBannedRights {
        send_messages: false,
        send_media: media.into_iter().all(no),
        send_plain: no(allow::TEXT),
        send_photos: no(allow::PHOTO),
        send_videos: no(allow::VIDEO),
        send_voices: no(allow::VOICE),
        send_roundvideos: no(allow::ROUND),
        send_audios: no(allow::MUSIC),
        send_docs: no(allow::FILES),
        send_stickers: no(allow::STICKERS),
        send_gifs: no(allow::STICKERS),
        send_games: no(allow::STICKERS),
        send_inline: no(allow::STICKERS),
        send_polls: no(allow::POLLS),
        embed_links: no(allow::LINKS),
        send_reactions: no(allow::REACT),
        invite_users: no(allow::INVITE),
        pin_messages: no(allow::PIN),
        change_info: no(allow::INFO),
        manage_topics: no(allow::TOPICS),
        ..base
    }
}

/// Сырые сведения о чате: то, что нужно и чтобы показать, и чтобы изменить.
struct Full {
    info: Info,
    banned: tl::types::ChatBannedRights,
    custom: Vec<tl::enums::Reaction>,
    reactions_limit: Option<i32>,
    forum_tabs: bool,
}

fn reactions(raw: Option<tl::enums::ChatReactions>) -> (Reactions, Vec<tl::enums::Reaction>) {
    use tl::enums::{ChatReactions as C, Reaction as R};
    match raw {
        None | Some(C::None) => (Reactions::Off, Vec::new()),
        Some(C::All(_)) => (Reactions::All, Vec::new()),
        Some(C::Some(s)) => {
            let (mut plain, mut custom) = (Vec::new(), Vec::new());
            for r in s.reactions {
                match r {
                    R::Emoji(e) => plain.push(e.emoticon),
                    other => custom.push(other),
                }
            }
            (Reactions::Some(plain), custom)
        }
    }
}

async fn full(client: &Client, peer: PeerRef) -> anyhow::Result<Full> {
    use tl::enums::{Chat as C, ChatFull as F};
    let wanted = chat_id(peer)?;
    let tl::enums::messages::ChatFull::Full(found) = if is_channel(peer) {
        client.invoke(&tl::functions::channels::GetFullChannel { channel: peer.into() }).await?
    } else {
        client.invoke(&tl::functions::messages::GetFullChat { chat_id: wanted }).await?
    };
    let gone = tr("чат недоступен", "chat unavailable");
    let chat = found.chats.into_iter().find(|c| groups::bare(c) == wanted).context(gone)?;
    let (kind, owner, rights, banned, title, username, forum, forum_tabs) = match chat {
        C::Chat(c) => (Kind::Basic, c.creator, c.admin_rights, c.default_banned_rights, c.title, String::new(), false, false),
        C::Channel(c) => {
            let kind = if c.broadcast { Kind::Channel } else { Kind::Supergroup };
            let username = c.username.or_else(|| {
                c.usernames.into_iter().flatten().find_map(|tl::enums::Username::Username(u)| u.active.then_some(u.username))
            });
            (kind, c.creator, c.admin_rights, c.default_banned_rights, c.title, username.unwrap_or_default(), c.forum, c.forum_tabs)
        }
        _ => anyhow::bail!(gone),
    };
    let (about, slow, available, reactions_limit, requests) = match found.full_chat {
        F::Full(f) => (f.about, 0, f.available_reactions, f.reactions_limit, f.requests_pending),
        F::ChannelFull(f) => (f.about, f.slowmode_seconds.unwrap_or(0), f.available_reactions, f.reactions_limit, f.requests_pending),
        _ => anyhow::bail!(gone),
    };
    let banned = banned.map_or_else(free, |tl::enums::ChatBannedRights::Rights(r)| r);
    let (reactions, custom) = reactions(available);
    let mine = Mine { owner, admin: rights.as_ref().map(admin_bits) };
    let info = Info {
        kind,
        title,
        about,
        username,
        mine,
        perms: allowed_bits(&banned),
        slow,
        reactions,
        emojis: Vec::new(),
        forum,
        requests: requests.unwrap_or(0),
    };
    Ok(Full { info, banned, custom, reactions_limit, forum_tabs })
}

/// Люди из ответа: запоминает ключи доступа и отдаёт имена по номерам.
fn known(users: Vec<tl::enums::User>) -> HashMap<i64, (Person, bool)> {
    users.into_iter().filter_map(groups::remember).map(|(p, me)| (p.id, (p, me))).collect()
}

async fn participants(client: &Client, peer: PeerRef, filter: tl::enums::ChannelParticipantsFilter) -> anyhow::Result<(Vec<tl::enums::ChannelParticipant>, HashMap<i64, (Person, bool)>)> {
    let request = tl::functions::channels::GetParticipants { channel: peer.into(), filter, offset: 0, limit: 200, hash: 0 };
    Ok(match client.invoke(&request).await? {
        tl::enums::channels::ChannelParticipants::Participants(p) => (p.participants, known(p.users)),
        _ => (Vec::new(), HashMap::new()),
    })
}

/// Участник: номер и, если он администратор, его права и подпись.
struct Seat {
    user: i64,
    owner: bool,
    rights: Option<u32>,
    rank: String,
    editable: bool,
}

fn seat(p: tl::enums::ChannelParticipant) -> Option<Seat> {
    use tl::enums::ChannelParticipant as P;
    let plain = |user| Seat { user, owner: false, rights: None, rank: String::new(), editable: false };
    Some(match p {
        P::Participant(x) => plain(x.user_id),
        P::ParticipantSelf(x) => plain(x.user_id),
        P::Creator(x) => Seat { user: x.user_id, owner: true, rights: Some(admin_bits(&x.admin_rights)), rank: x.rank.unwrap_or_default(), editable: false },
        P::Admin(x) => Seat { user: x.user_id, owner: false, rights: Some(admin_bits(&x.admin_rights)), rank: x.rank.unwrap_or_default(), editable: x.can_edit },
        P::Banned(_) | P::Left(_) => return None,
    })
}

async fn admins(client: &Client, peer: PeerRef) -> anyhow::Result<Reply> {
    let (seats, people): (Vec<Seat>, HashMap<i64, (Person, bool)>) = if is_channel(peer) {
        use tl::enums::ChannelParticipantsFilter as F;
        let (admins, mut people) = participants(client, peer, F::ChannelParticipantsAdmins).await?;
        let mut seats: Vec<Seat> = admins.into_iter().filter_map(seat).collect();
        // Остальные — кого можно назначить. Подписчиков канала может и не отдать: тогда список пуст.
        if let Ok((recent, more)) = participants(client, peer, F::ChannelParticipantsRecent).await {
            seats.extend(recent.into_iter().filter_map(seat).filter(|s| s.rights.is_none()));
            people.extend(more);
        }
        (seats, people)
    } else {
        let tl::enums::messages::ChatFull::Full(found) = client.invoke(&tl::functions::messages::GetFullChat { chat_id: chat_id(peer)? }).await?;
        let tl::enums::ChatFull::Full(info) = found.full_chat else { anyhow::bail!(tr("чат недоступен", "chat unavailable")) };
        let tl::enums::ChatParticipants::Participants(list) = info.participants else { anyhow::bail!(tr("список участников недоступен", "the member list is unavailable")) };
        let owner = found.users.iter().any(|u| matches!(u, tl::enums::User::User(u) if u.is_self))
            && found.chats.iter().any(|c| matches!(c, tl::enums::Chat::Chat(c) if c.creator));
        let seats = list
            .participants
            .into_iter()
            .map(|p| {
                use tl::enums::ChatParticipant as P;
                let (user, is_owner, is_admin) = match p {
                    P::Participant(x) => (x.user_id, false, false),
                    P::Creator(x) => (x.user_id, true, true),
                    P::Admin(x) => (x.user_id, false, true),
                };
                Seat { user, owner: is_owner, rights: is_admin.then_some(0), rank: String::new(), editable: owner && !is_owner }
            })
            .collect();
        (seats, known(found.users))
    };
    let (mut list, mut others) = (Vec::new(), Vec::new());
    for s in seats {
        let Some((person, is_me)) = people.get(&s.user).cloned() else { continue };
        match s.rights {
            Some(rights) => list.push(Admin { person, owner: s.owner, rights, rank: s.rank, editable: s.editable, is_me }),
            None if !is_me => others.push(person),
            None => {}
        }
    }
    Ok(Reply::Admins { admins: list, others })
}

async fn restrictions(client: &Client, peer: PeerRef) -> anyhow::Result<Reply> {
    use tl::enums::ChannelParticipantsFilter as F;
    let mut list = Vec::new();
    for (banned, filter) in [
        (false, F::ChannelParticipantsBanned(tl::types::ChannelParticipantsBanned { q: String::new() })),
        (true, F::ChannelParticipantsKicked(tl::types::ChannelParticipantsKicked { q: String::new() })),
    ] {
        let (found, people) = participants(client, peer, filter).await?;
        for p in found {
            let tl::enums::ChannelParticipant::Banned(p) = p else { continue };
            let tl::enums::Peer::User(user) = p.peer else { continue };
            let Some((person, _)) = people.get(&user.user_id).cloned() else { continue };
            let tl::enums::ChatBannedRights::Rights(rights) = p.banned_rights;
            list.push(Restricted { person, banned, allowed: allowed_bits(&rights) });
        }
    }
    let others = match participants(client, peer, F::ChannelParticipantsRecent).await {
        Ok((recent, people)) => recent
            .into_iter()
            .filter_map(seat)
            .filter(|s| s.rights.is_none())
            .filter_map(|s| people.get(&s.user).cloned())
            .filter(|(p, me)| !me && !list.iter().any(|r| r.person.id == p.id))
            .map(|(p, _)| p)
            .collect(),
        Err(_) => Vec::new(),
    };
    Ok(Reply::Restrictions { list, others })
}

fn link(invite: tl::enums::ExportedChatInvite) -> Option<Link> {
    let tl::enums::ExportedChatInvite::ChatInviteExported(i) = invite else { return None };
    Some(Link {
        link: i.link,
        title: i.title.unwrap_or_default(),
        expire: i.expire_date.map_or(0, i64::from),
        limit: i.usage_limit.unwrap_or(0),
        used: i.usage.unwrap_or(0),
        approval: i.request_needed,
        revoked: i.revoked,
        permanent: i.permanent,
    })
}

async fn read(client: &Client, peer: PeerRef, request: Request) -> anyhow::Result<Reply> {
    Ok(match request {
        Request::Load => {
            let mut info = full(client, peer).await?.info;
            // Без списка эмодзи экран всё равно полезен.
            if let Ok(tl::enums::messages::AvailableReactions::Reactions(found)) = client.invoke(&tl::functions::messages::GetAvailableReactions { hash: 0 }).await {
                info.emojis = found
                    .reactions
                    .into_iter()
                    .filter_map(|tl::enums::AvailableReaction::Reaction(r)| (!r.inactive && !r.premium).then_some(r.reaction))
                    .collect();
            }
            Reply::Info(info)
        }
        Request::Links => {
            let mut list = Vec::new();
            for revoked in [false, true] {
                let tl::enums::messages::ExportedChatInvites::Invites(found) = client
                    .invoke(&tl::functions::messages::GetExportedChatInvites {
                        revoked,
                        peer: peer.into(),
                        admin_id: tl::enums::InputUser::UserSelf,
                        offset_date: None,
                        offset_link: None,
                        limit: 50,
                    })
                    .await?;
                list.extend(found.invites.into_iter().filter_map(link));
            }
            Reply::Links(list)
        }
        Request::JoinRequests => {
            let tl::enums::messages::ChatInviteImporters::Importers(found) = client
                .invoke(&tl::functions::messages::GetChatInviteImporters {
                    requested: true,
                    subscription_expired: false,
                    peer: peer.into(),
                    link: None,
                    q: None,
                    offset_date: 0,
                    offset_user: tl::enums::InputUser::Empty,
                    limit: 100,
                })
                .await?;
            let people = known(found.users);
            Reply::JoinRequests(
                found
                    .importers
                    .into_iter()
                    .filter_map(|tl::enums::ChatInviteImporter::Importer(i)| Some((people.get(&i.user_id)?.0.clone(), i.about.unwrap_or_default())))
                    .collect(),
            )
        }
        Request::Admins => admins(client, peer).await?,
        Request::Restrictions => restrictions(client, peer).await?,
        _ => anyhow::bail!("not a read request"),
    })
}

fn expire_date(form: &LinkForm) -> i32 {
    if form.expire_in == 0 { 0 } else { (now() + form.expire_in) as i32 }
}

async fn edit_banned(client: &Client, peer: PeerRef, user: i64, rights: tl::types::ChatBannedRights) -> anyhow::Result<()> {
    client
        .invoke(&tl::functions::channels::EditBanned { channel: peer.into(), participant: groups::person(user)?.into(), banned_rights: rights.into() })
        .await?;
    Ok(())
}

/// Супергруппа, в которую превратилась обычная группа.
async fn upgrade(client: &Client, refs: &Refs, peer: PeerRef) -> anyhow::Result<Chat> {
    let updates = client.invoke(&tl::functions::messages::MigrateChat { chat_id: chat_id(peer)? }).await?;
    let chats = match updates {
        tl::enums::Updates::Updates(u) => u.chats,
        tl::enums::Updates::Combined(u) => u.chats,
        _ => Vec::new(),
    };
    // В ответе есть и прежняя группа: нужна именно новая.
    let new = chats.into_iter().find_map(|c| match c {
        tl::enums::Chat::Channel(c) => Some((c.id, c.access_hash?, c.title)),
        _ => None,
    });
    let (bare, hash, title) = new.context(tr("группа преобразована, но Telegram не прислал новую: она появится в списке чуть позже", "upgraded, but Telegram did not return the new group: it will appear in the list shortly"))?;
    let found = PeerRef { id: PeerId::channel(bare).context(tr("чат не найден", "chat not found"))?, auth: PeerAuth::from_hash(hash) };
    let id = found.id.bot_api_dialog_id_unchecked();
    if let Ok(mut r) = refs.lock() {
        r.insert(id, found);
    }
    Ok(groups::new_chat(id, title, false))
}

async fn delete(client: &Client, peer: PeerRef) -> anyhow::Result<()> {
    if is_channel(peer) {
        client.invoke(&tl::functions::channels::DeleteChannel { channel: peer.into() }).await?;
        return Ok(());
    }
    client.invoke(&tl::functions::messages::DeleteChat { chat_id: chat_id(peer)? }).await?;
    // Переписка может остаться в списке; группы уже нет, так что неудача здесь не важна.
    let history = tl::functions::messages::DeleteHistory { just_clear: false, revoke: false, peer: peer.into(), max_id: 0, min_date: None, max_date: None };
    let _ = client.invoke(&history).await;
    Ok(())
}

async fn change(client: &Client, peer: PeerRef, request: Request) -> anyhow::Result<()> {
    match request {
        Request::SetInfo { title, about } => {
            if let Some(title) = title {
                if is_channel(peer) {
                    client.invoke(&tl::functions::channels::EditTitle { channel: peer.into(), title }).await?;
                } else {
                    client.invoke(&tl::functions::messages::EditChatTitle { chat_id: chat_id(peer)?, title }).await?;
                }
            }
            if let Some(about) = about {
                client.invoke(&tl::functions::messages::EditChatAbout { peer: peer.into(), about }).await?;
            }
        }
        Request::SetPhoto(path) => {
            groups::check_photo(&path)?;
            groups::set_photo(client, peer, &path).await?;
        }
        Request::SetUsername(username) => {
            client.invoke(&tl::functions::channels::UpdateUsername { channel: peer.into(), username }).await?;
        }
        Request::CreateLink(form) => {
            client
                .invoke(&tl::functions::messages::ExportChatInvite {
                    legacy_revoke_permanent: false,
                    request_needed: form.approval,
                    peer: peer.into(),
                    expire_date: (form.expire_in != 0).then(|| expire_date(&form)),
                    // С заявками ограничение по числу людей Telegram не принимает.
                    usage_limit: (!form.approval && form.limit != 0).then_some(form.limit),
                    title: (!form.title.is_empty()).then(|| form.title.clone()),
                    subscription_pricing: None,
                })
                .await?;
        }
        Request::EditLink { link, form } => {
            client
                .invoke(&tl::functions::messages::EditExportedChatInvite {
                    revoked: false,
                    peer: peer.into(),
                    link,
                    expire_date: Some(expire_date(&form)),
                    usage_limit: Some(if form.approval { 0 } else { form.limit }),
                    request_needed: Some(form.approval),
                    title: Some(form.title),
                })
                .await?;
        }
        Request::RevokeLink(link) => {
            client
                .invoke(&tl::functions::messages::EditExportedChatInvite {
                    revoked: true,
                    peer: peer.into(),
                    link,
                    expire_date: None,
                    usage_limit: None,
                    request_needed: None,
                    title: None,
                })
                .await?;
        }
        Request::DeleteLink(link) => {
            client.invoke(&tl::functions::messages::DeleteExportedChatInvite { peer: peer.into(), link }).await?;
        }
        Request::AnswerJoin { user, approve } => {
            client
                .invoke(&tl::functions::messages::HideChatJoinRequest { approved: approve, peer: peer.into(), user_id: groups::person(user)?.into() })
                .await?;
        }
        Request::SetPermissions { perms, slow } => {
            let old = full(client, peer).await?;
            if old.info.perms != perms {
                let banned_rights = with_allowed(old.banned, perms).into();
                client.invoke(&tl::functions::messages::EditChatDefaultBannedRights { peer: peer.into(), banned_rights }).await?;
            }
            if old.info.slow != slow && old.info.kind == Kind::Supergroup {
                client.invoke(&tl::functions::channels::ToggleSlowMode { channel: peer.into(), seconds: slow }).await?;
            }
        }
        Request::SetAdmin { user, rights, rank } => {
            let found = groups::person(user)?;
            if !is_channel(peer) {
                let request = tl::functions::messages::EditChatAdmin { chat_id: chat_id(peer)?, user_id: found.into(), is_admin: rights.is_some() };
                client.invoke(&request).await?;
                return Ok(());
            }
            let admin_rights = match rights {
                Some(bits) => {
                    let request = tl::functions::channels::GetParticipant { channel: peer.into(), participant: found.into() };
                    let tl::enums::channels::ChannelParticipant::Participant(old) = client.invoke(&request).await?;
                    let base = match old.participant {
                        tl::enums::ChannelParticipant::Admin(a) => {
                            let tl::enums::ChatAdminRights::Rights(r) = a.admin_rights;
                            r
                        }
                        _ => no_admin(),
                    };
                    with_admin_bits(base, bits)
                }
                None => no_admin(),
            };
            let request = tl::functions::channels::EditAdmin { channel: peer.into(), user_id: found.into(), admin_rights: admin_rights.into(), rank: Some(rank) };
            client.invoke(&request).await?;
        }
        Request::Restrict { user, allowed } => {
            let rights = if allowed == allow::ALL { free() } else { with_allowed(free(), allowed) };
            edit_banned(client, peer, user, rights).await?;
        }
        Request::Ban { user } => {
            edit_banned(client, peer, user, tl::types::ChatBannedRights { view_messages: true, ..with_allowed(free(), 0) }).await?;
        }
        Request::Unban { user } => edit_banned(client, peer, user, free()).await?,
        Request::SetReactions(chosen) => {
            let old = full(client, peer).await?;
            let available_reactions = match chosen {
                Reactions::Off => tl::enums::ChatReactions::None,
                Reactions::All => tl::types::ChatReactionsAll { allow_custom: false }.into(),
                Reactions::Some(list) => {
                    let mut reactions: Vec<tl::enums::Reaction> = list.into_iter().map(|emoticon| tl::types::ReactionEmoji { emoticon }.into()).collect();
                    // Кастомные эмодзи здесь не выбираются, но и не пропадают.
                    reactions.extend(old.custom);
                    tl::types::ChatReactionsSome { reactions }.into()
                }
            };
            client
                .invoke(&tl::functions::messages::SetChatAvailableReactions {
                    peer: peer.into(),
                    available_reactions,
                    reactions_limit: old.reactions_limit,
                    paid_enabled: None,
                })
                .await?;
        }
        Request::SetTopics(on) => {
            let tabs = full(client, peer).await?.forum_tabs;
            client.invoke(&tl::functions::channels::ToggleForum { channel: peer.into(), enabled: on, tabs, sidebar: false }).await?;
        }
        // Их выполняют `upgrade` и `delete`.
        Request::Upgrade | Request::Delete => {}
        Request::Load | Request::Links | Request::JoinRequests | Request::Admins | Request::Restrictions => {}
    }
    Ok(())
}

/// Одна придуманная группа или канал.
struct Room {
    info: Info,
    links: Vec<Link>,
    requests: Vec<(Person, String)>,
    admins: Vec<Admin>,
    others: Vec<Person>,
    restricted: Vec<Restricted>,
    made: u32,
}

/// Демо-режим. Чат 4 — я администратор с частью прав, остальные группы и каналы — мои.
/// Имя `taken_name` занято: так проверяется показ отказа.
pub(super) struct Demo {
    chats: Vec<Chat>,
    rooms: HashMap<i64, Room>,
}

fn demo_person(id: i64, name: &str) -> Person {
    Person { id, name: name.into() }
}

fn demo_room(chat: i64, channel: bool, title: String) -> Room {
    let owner = chat != 4;
    let mine = Mine { owner, admin: (!owner).then_some(admin::INVITE | admin::BAN | admin::DELETE) };
    let admin_of = |person: Person, owner: bool, rights, rank: &str, editable, is_me| Admin { person, owner, rights, rank: rank.into(), editable, is_me };
    let admins = if owner {
        vec![
            admin_of(demo_person(1, "Я"), true, admin::ALL, "", false, true),
            admin_of(demo_person(100, "Анна"), false, admin::BAN | admin::DELETE, "модератор", true, false),
        ]
    } else {
        vec![
            admin_of(demo_person(100, "Анна"), true, admin::ALL, "", false, false),
            admin_of(demo_person(1, "Я"), false, mine.admin.unwrap_or(0), "", false, true),
        ]
    };
    Room {
        info: Info {
            kind: if channel { Kind::Channel } else { Kind::Supergroup },
            title,
            about: "Демо: описание, которое можно изменить.".into(),
            username: String::new(),
            mine,
            perms: allow::ALL & !(allow::PIN | allow::INFO),
            slow: 0,
            reactions: Reactions::All,
            emojis: ["👍", "👎", "❤", "🔥", "🥰", "👏", "😁", "🤔", "🤯", "😱", "🎉", "🤩"].map(String::from).to_vec(),
            forum: false,
            requests: 2,
        },
        links: vec![
            Link { link: "https://t.me/+demoPrimaryLink".into(), permanent: true, used: 12, ..Default::default() },
            Link { link: "https://t.me/+demoForFriends".into(), title: "Друзьям".into(), limit: 10, used: 3, ..Default::default() },
        ],
        requests: vec![(demo_person(104, "Дарья"), "Хочу в группу".into()), (demo_person(105, "Егор"), String::new())],
        admins,
        others: vec![demo_person(101, "Борис"), demo_person(102, "Вера")],
        restricted: vec![
            Restricted { person: demo_person(103, "Глеб"), banned: false, allowed: allow::ALL & !(allow::STICKERS | allow::PHOTO) },
            Restricted { person: demo_person(107, "Саша"), banned: true, allowed: 0 },
        ],
        made: 0,
    }
}

impl Demo {
    pub fn new(chats: &[Chat]) -> Self {
        Self { chats: chats.to_vec(), rooms: HashMap::new() }
    }

    pub fn handle(&mut self, chat: i64, request: Request) -> Vec<Reply> {
        if matches!(request, Request::Delete) {
            self.rooms.remove(&chat);
            self.chats.retain(|c| c.id != chat);
            return vec![Reply::Deleted];
        }
        let found = self.chats.iter().find(|c| c.id == chat);
        let channel = found.is_some_and(|c| c.kind == ChatKind::Channel);
        let title = found.map_or_else(|| "Демо".to_string(), |c| c.name.clone());
        let room = self.rooms.entry(chat).or_insert_with(|| {
            let mut room = demo_room(chat, channel, title);
            // CIEL_DEMO_BASIC=1: вторая группа обычная, её можно преобразовать.
            if chat == 2 && std::env::var_os("CIEL_DEMO_BASIC").is_some() {
                room.info.kind = Kind::Basic;
            }
            room
        });
        if matches!(request, Request::Upgrade) && room.info.kind == Kind::Basic {
            let Some(mut room) = self.rooms.remove(&chat) else { return Vec::new() };
            room.info.kind = Kind::Supergroup;
            let new = groups::new_chat(2000 + chat, room.info.title.clone(), false);
            self.rooms.insert(new.id, room);
            self.chats.push(new.clone());
            return vec![Reply::Upgraded(new)];
        }
        if request.reads() {
            return vec![answer(room, request)];
        }
        let reads = refresh(&request);
        let mut replies = vec![match apply(room, request) {
            Ok(()) => Reply::Done,
            Err(e) => Reply::Failed(explain(e)),
        }];
        replies.extend(reads.into_iter().map(|r| answer(room, r)));
        replies
    }
}

fn answer(room: &Room, request: Request) -> Reply {
    match request {
        Request::Links => Reply::Links(room.links.clone()),
        Request::JoinRequests => Reply::JoinRequests(room.requests.clone()),
        Request::Admins => Reply::Admins { admins: room.admins.clone(), others: room.others.clone() },
        Request::Restrictions => Reply::Restrictions { list: room.restricted.clone(), others: room.others.clone() },
        _ => Reply::Info(room.info.clone()),
    }
}

/// Имя человека, где бы он ни был.
fn demo_find(room: &Room, user: i64) -> Option<Person> {
    let admins = room.admins.iter().map(|a| &a.person);
    let restricted = room.restricted.iter().map(|r| &r.person);
    admins.chain(restricted).chain(&room.others).find(|p| p.id == user).cloned()
}

fn apply(room: &mut Room, request: Request) -> Result<(), &'static str> {
    match request {
        Request::SetInfo { title, about } => {
            if let Some(title) = title {
                room.info.title = title;
            }
            if let Some(about) = about {
                room.info.about = about;
            }
        }
        Request::SetPhoto(path) => {
            if groups::check_photo(&path).is_err() {
                return Err("PHOTO_INVALID");
            }
        }
        Request::SetUsername(name) => {
            if name == "taken_name" {
                return Err("USERNAME_OCCUPIED");
            }
            room.info.username = name;
        }
        Request::CreateLink(form) => {
            room.made += 1;
            let link = format!("https://t.me/+demoNew{}", room.made);
            room.links.push(demo_link(link, form));
        }
        Request::EditLink { link, form } => {
            let old = room.links.iter_mut().find(|l| l.link == link).ok_or("INVITE_HASH_EXPIRED")?;
            *old = Link { used: old.used, permanent: old.permanent, ..demo_link(link, form) };
        }
        Request::RevokeLink(link) => {
            let old = room.links.iter_mut().find(|l| l.link == link).ok_or("INVITE_HASH_EXPIRED")?;
            old.revoked = true;
            if old.permanent {
                room.made += 1;
                room.links.insert(0, Link { link: format!("https://t.me/+demoNew{}", room.made), permanent: true, ..Default::default() });
            }
        }
        Request::DeleteLink(link) => room.links.retain(|l| l.link != link || !l.revoked),
        Request::AnswerJoin { user, approve } => {
            let at = room.requests.iter().position(|(p, _)| p.id == user).ok_or("HIDE_REQUESTER_MISSING")?;
            let (person, _) = room.requests.remove(at);
            if approve {
                room.others.push(person);
            }
            room.info.requests = room.requests.len() as i32;
        }
        Request::SetPermissions { perms, slow } => (room.info.perms, room.info.slow) = (perms, slow),
        Request::SetAdmin { user, rights, rank } => {
            let person = demo_find(room, user).ok_or("USER_NOT_PARTICIPANT")?;
            room.admins.retain(|a| a.person.id != user);
            room.others.retain(|p| p.id != user);
            match rights {
                Some(rights) => room.admins.push(Admin { person, owner: false, rights, rank, editable: true, is_me: false }),
                None => room.others.push(person),
            }
        }
        Request::Restrict { user, allowed } => {
            let person = demo_find(room, user).ok_or("USER_NOT_PARTICIPANT")?;
            room.restricted.retain(|r| r.person.id != user);
            if !room.others.iter().any(|p| p.id == user) {
                room.others.push(person.clone());
            }
            if allowed != allow::ALL {
                room.others.retain(|p| p.id != user);
                room.restricted.push(Restricted { person, banned: false, allowed });
            }
        }
        Request::Ban { user } => {
            let person = demo_find(room, user).ok_or("USER_NOT_PARTICIPANT")?;
            room.restricted.retain(|r| r.person.id != user);
            room.others.retain(|p| p.id != user);
            room.restricted.push(Restricted { person, banned: true, allowed: 0 });
        }
        Request::Unban { user } => room.restricted.retain(|r| r.person.id != user),
        Request::SetReactions(chosen) => room.info.reactions = chosen,
        Request::SetTopics(on) => room.info.forum = on,
        Request::Upgrade => return Err("CHAT_ID_INVALID"),
        Request::Delete => {}
        Request::Load | Request::Links | Request::JoinRequests | Request::Admins | Request::Restrictions => {}
    }
    Ok(())
}

fn demo_link(link: String, form: LinkForm) -> Link {
    Link {
        link,
        title: form.title,
        expire: if form.expire_in == 0 { 0 } else { now() + form.expire_in },
        limit: if form.approval { 0 } else { form.limit },
        approval: form.approval,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_survive_the_round_trip() {
        for bits in [allow::ALL, 0, allow::TEXT | allow::PHOTO, allow::ALL & !allow::STICKERS] {
            assert_eq!(allowed_bits(&with_allowed(free(), bits)), bits);
        }
        // Чего на экране нет, то не меняется.
        let base = tl::types::ChatBannedRights { edit_rank: true, ..free() };
        assert!(with_allowed(base, allow::ALL).edit_rank);
        // Запрет всех медиа читается и по старым общим флагам.
        let old = tl::types::ChatBannedRights { send_media: true, ..free() };
        assert_eq!(allowed_bits(&old) & (allow::PHOTO | allow::FILES | allow::TEXT), allow::TEXT);
    }

    #[test]
    fn admin_rights_keep_what_is_not_on_screen() {
        let base = tl::types::ChatAdminRights { manage_ranks: true, post_stories: true, ..no_admin() };
        let new = with_admin_bits(base, admin::BAN | admin::STORIES);
        assert!(new.ban_users && new.manage_ranks && new.other && !new.add_admins);
        // Частичные права на истории не расширяются.
        assert!(new.post_stories && !new.delete_stories);
        assert_eq!(admin_bits(&new.into()), admin::BAN | admin::STORIES);
    }

    fn demo() -> Demo {
        Demo::new(&[])
    }

    #[test]
    fn a_refused_change_leaves_the_old_value_and_says_why() {
        let replies = demo().handle(2, Request::SetUsername("taken_name".into()));
        assert!(matches!(&replies[0], Reply::Failed(e) if e.contains("занято") || e.contains("taken")));
        assert!(matches!(&replies[1], Reply::Info(i) if i.username.is_empty()));
    }

    #[test]
    fn revoking_the_main_link_gives_a_new_one() {
        let replies = demo().handle(2, Request::RevokeLink("https://t.me/+demoPrimaryLink".into()));
        let Reply::Links(links) = &replies[1] else { panic!() };
        assert!(links.iter().any(|l| l.permanent && !l.revoked));
        assert!(links.iter().any(|l| l.permanent && l.revoked));
    }

    #[test]
    fn upgrading_moves_the_group_to_a_new_chat() {
        let mut demo = demo();
        demo.handle(2, Request::Load);
        demo.rooms.get_mut(&2).unwrap().info.kind = Kind::Basic;
        let replies = demo.handle(2, Request::Upgrade);
        let [Reply::Upgraded(new)] = &replies[..] else { panic!() };
        assert!(new.id != 2);
        assert!(matches!(&demo.handle(new.id, Request::Load)[0], Reply::Info(i) if i.kind == Kind::Supergroup));
        // Супергруппу второй раз не преобразовать: отказ и прежние сведения.
        assert!(matches!(&demo.handle(new.id, Request::Upgrade)[..], [Reply::Failed(_), Reply::Info(_)]));
        assert!(matches!(&demo.handle(new.id, Request::Delete)[..], [Reply::Deleted]));
    }

    #[test]
    fn banning_and_unbanning() {
        let mut demo = demo();
        let list = |replies: &[Reply]| match &replies[1] {
            Reply::Restrictions { list, .. } => list.clone(),
            _ => panic!(),
        };
        let banned = list(&demo.handle(2, Request::Ban { user: 101 }));
        assert!(banned.iter().any(|r| r.person.id == 101 && r.banned));
        let after = list(&demo.handle(2, Request::Unban { user: 101 }));
        assert!(!after.iter().any(|r| r.person.id == 101));
    }
}
