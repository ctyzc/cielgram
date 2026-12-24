//! Запросы аккаунта: сеансы, приватность, чёрный список.

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard},
};

use anyhow::Context as _;
use grammers_client::{Client, tl};
use grammers_session::types::{PeerAuth, PeerId, PeerRef};

use super::{Refs, Tx};
use crate::{
    account::{Area, Audience, Extra, Key, Reply, Request, Rules, Session, Who, explain},
    groups::Person,
    lang::tr,
    model::Event,
};

static PEERS: std::sync::OnceLock<Mutex<HashMap<i64, PeerRef>>> = std::sync::OnceLock::new();

/// Ключи доступа у каждого аккаунта свои.
pub(super) fn reset() {
    peers().clear();
}

/// Люди и чаты из ответов этого модуля: без ключа доступа к ним не обратиться.
fn peers() -> MutexGuard<'static, HashMap<i64, PeerRef>> {
    PEERS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Запоминает человека; отдаёт его и пометку «это я».
fn user(raw: tl::enums::User) -> Option<(Person, bool)> {
    let tl::enums::User::User(u) = raw else { return None };
    let id = PeerId::user(u.id)?;
    peers().insert(id.bot_api_dialog_id_unchecked(), PeerRef { id, auth: PeerAuth::from_hash(u.access_hash.unwrap_or(0)) });
    let name = [u.first_name.unwrap_or_default(), u.last_name.unwrap_or_default()].join(" ").trim().to_string();
    let name = if u.deleted || name.is_empty() { tr("Удалённый аккаунт", "Deleted account").to_string() } else { name };
    Some((Person { id: u.id, name }, u.is_self))
}

/// Группа или канал: id в списке чатов, голый id и название. Заодно запоминает адрес.
fn chat(raw: tl::enums::Chat) -> Option<(i64, i64, String)> {
    use tl::enums::Chat as C;
    let (id, bare, hash, title) = match raw {
        C::Chat(c) => (PeerId::chat(c.id)?, c.id, 0, c.title),
        C::Forbidden(c) => (PeerId::chat(c.id)?, c.id, 0, c.title),
        C::Channel(c) => (PeerId::channel(c.id)?, c.id, c.access_hash.unwrap_or(0), c.title),
        C::ChannelForbidden(c) => (PeerId::channel(c.id)?, c.id, c.access_hash, c.title),
        // Пустые и сообщества: в исключения не попадают.
        _ => return None,
    };
    let dialog = id.bot_api_dialog_id_unchecked();
    peers().insert(dialog, PeerRef { id, auth: PeerAuth::from_hash(hash) });
    Some((dialog, bare, title))
}

pub(super) async fn run(client: Client, tx: Tx, refs: Refs, request: Request) {
    let area = match &request {
        Request::Sessions | Request::EndSession { .. } | Request::EndOthers => Area::Sessions,
        Request::Privacy { key } | Request::SetPrivacy { key, .. } => Area::Privacy(*key),
        Request::Contacts => Area::Contacts,
        Request::Blocked | Request::Unblock { .. } => Area::Blocked,
        Request::Status { chat } | Request::Block { chat } => Area::Profile(*chat),
    };
    // Список сеансов перечитывается после завершения, даже неудачного: часть могла закрыться.
    let ended = matches!(request, Request::EndSession { .. } | Request::EndOthers);
    if let Err(e) = handle(&client, &tx, &refs, request).await {
        let _ = tx.send(Event::Account(Reply::Failed { area, error: explain(&e.to_string()) })).await;
    }
    if ended {
        match sessions(&client).await {
            Ok(list) => {
                let _ = tx.send(Event::Account(Reply::Sessions(list))).await;
            }
            Err(e) => {
                let _ = tx.send(Event::Account(Reply::Failed { area, error: explain(&e.to_string()) })).await;
            }
        }
    }
}

async fn sessions(client: &Client) -> anyhow::Result<Vec<Session>> {
    let tl::enums::account::Authorizations::Authorizations(all) = client.invoke(&tl::functions::account::GetAuthorizations {}).await?;
    Ok(all
        .authorizations
        .into_iter()
        .map(|tl::enums::Authorization::Authorization(a)| Session {
            hash: a.hash,
            current: a.current,
            app: format!("{} {}", a.app_name, a.app_version).trim().to_string(),
            device: [a.device_model, format!("{} {}", a.platform, a.system_version).trim().to_string()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(", "),
            country: a.country,
            region: a.region,
            ip: a.ip,
            active: a.date_active.into(),
            incomplete: a.password_pending,
        })
        .collect())
}

fn input_key(key: Key) -> tl::enums::InputPrivacyKey {
    use tl::enums::InputPrivacyKey as K;
    match key {
        Key::Phone => K::PhoneNumber,
        Key::LastSeen => K::StatusTimestamp,
        Key::Photo => K::ProfilePhoto,
        Key::Forwards => K::Forwards,
        Key::Calls => K::PhoneCall,
        Key::Groups => K::ChatInvite,
        Key::Voice => K::VoiceMessages,
        Key::About => K::About,
        Key::Birthday => K::Birthday,
        Key::FindByPhone => K::AddedByPhone,
    }
}

fn read_rules(rules: Vec<tl::enums::PrivacyRule>) -> Rules {
    use tl::enums::PrivacyRule as R;
    let mut out = Rules::default();
    for rule in rules {
        match rule {
            R::PrivacyValueAllowAll => out.audience = Audience::Everybody,
            R::PrivacyValueAllowContacts => out.audience = Audience::Contacts,
            R::PrivacyValueDisallowAll | R::PrivacyValueDisallowContacts => {}
            R::PrivacyValueAllowUsers(r) => out.allow.extend(r.users.into_iter().map(Who::User)),
            R::PrivacyValueAllowChatParticipants(r) => out.allow.extend(r.chats.into_iter().map(Who::Chat)),
            R::PrivacyValueDisallowUsers(r) => out.deny.extend(r.users.into_iter().map(Who::User)),
            R::PrivacyValueDisallowChatParticipants(r) => out.deny.extend(r.chats.into_iter().map(Who::Chat)),
            R::PrivacyValueAllowCloseFriends => out.extra.push(Extra::CloseFriends),
            R::PrivacyValueAllowPremium => out.extra.push(Extra::Premium),
            R::PrivacyValueAllowBots => out.extra.push(Extra::AllowBots),
            R::PrivacyValueDisallowBots => out.extra.push(Extra::DisallowBots),
        }
    }
    out
}

/// Правила для сервера. Человек без известного адреса — отказ, а не молчаливая потеря исключения.
fn write_rules(rules: &Rules, person: impl Fn(i64) -> Option<tl::enums::InputUser>) -> anyhow::Result<Vec<tl::enums::InputPrivacyRule>> {
    use tl::enums::InputPrivacyRule as R;
    let split = |list: &[Who]| -> anyhow::Result<(Vec<tl::enums::InputUser>, Vec<i64>)> {
        let (mut users, mut chats) = (Vec::new(), Vec::new());
        for who in list {
            match *who {
                Who::User(id) => users.push(person(id).context(tr("человек из исключений не найден, откройте настройку ещё раз", "a person in the exceptions was not found, open the setting again"))?),
                Who::Chat(id) => chats.push(id),
            }
        }
        Ok((users, chats))
    };
    let mut out = Vec::new();
    let (users, chats) = split(&rules.allow)?;
    if !users.is_empty() {
        out.push(tl::types::InputPrivacyValueAllowUsers { users }.into());
    }
    if !chats.is_empty() {
        out.push(tl::types::InputPrivacyValueAllowChatParticipants { chats }.into());
    }
    for extra in &rules.extra {
        out.push(match extra {
            Extra::CloseFriends => R::InputPrivacyValueAllowCloseFriends,
            Extra::Premium => R::InputPrivacyValueAllowPremium,
            Extra::AllowBots => R::InputPrivacyValueAllowBots,
            Extra::DisallowBots => R::InputPrivacyValueDisallowBots,
        });
    }
    let (users, chats) = split(&rules.deny)?;
    if !users.is_empty() {
        out.push(tl::types::InputPrivacyValueDisallowUsers { users }.into());
    }
    if !chats.is_empty() {
        out.push(tl::types::InputPrivacyValueDisallowChatParticipants { chats }.into());
    }
    out.push(match rules.audience {
        Audience::Everybody => R::InputPrivacyValueAllowAll,
        Audience::Contacts => R::InputPrivacyValueAllowContacts,
        Audience::Nobody => R::InputPrivacyValueDisallowAll,
    });
    Ok(out)
}

/// Ответ сервера о настройке: правила и имена тех, кто в исключениях.
fn privacy_reply(key: Key, answer: tl::enums::account::PrivacyRules) -> Reply {
    let tl::enums::account::PrivacyRules::Rules(answer) = answer;
    let mut names: Vec<(Who, String)> = answer.users.into_iter().filter_map(user).map(|(p, _)| (Who::User(p.id), p.name)).collect();
    names.extend(answer.chats.into_iter().filter_map(chat).map(|(_, bare, title)| (Who::Chat(bare), title)));
    Reply::Privacy { key, rules: read_rules(answer.rules), names }
}

async fn blocked(client: &Client) -> anyhow::Result<Vec<Person>> {
    use tl::enums::contacts::Blocked as B;
    let mut out: Vec<Person> = Vec::new();
    let (mut offset, limit) = (0, 100);
    loop {
        let answer = client.invoke(&tl::functions::contacts::GetBlocked { my_stories_from: false, offset, limit }).await?;
        let (blocked, chats, users, total) = match answer {
            B::Blocked(b) => (b.blocked, b.chats, b.users, None),
            B::Slice(b) => (b.blocked, b.chats, b.users, Some(b.count)),
        };
        let mut names: HashMap<i64, String> = users.into_iter().filter_map(user).map(|(p, _)| (p.id, p.name)).collect();
        names.extend(chats.into_iter().filter_map(chat).map(|(dialog, _, title)| (dialog, title)));
        let got = blocked.len() as i32;
        for tl::enums::PeerBlocked::Blocked(b) in blocked {
            let id = match b.peer_id {
                tl::enums::Peer::User(p) => PeerId::user(p.user_id),
                tl::enums::Peer::Chat(p) => PeerId::chat(p.chat_id),
                tl::enums::Peer::Channel(p) => PeerId::channel(p.channel_id),
            };
            let Some(id) = id.map(|id| id.bot_api_dialog_id_unchecked()) else { continue };
            let name = names.get(&id).cloned().unwrap_or_else(|| tr("Без имени", "No name").into());
            out.push(Person { id, name });
        }
        offset += got;
        if got == 0 || total.is_none_or(|t| offset >= t) || offset >= 2000 {
            return Ok(out);
        }
    }
}

async fn handle(client: &Client, tx: &Tx, refs: &Refs, request: Request) -> anyhow::Result<()> {
    let known = |id: i64| {
        peers()
            .get(&id)
            .copied()
            .or_else(|| refs.lock().ok().and_then(|r| r.get(&id).copied()))
            .context(tr("чат не найден", "chat not found"))
    };
    let send = async |reply: Reply| {
        let _ = tx.send(Event::Account(reply)).await;
    };
    match request {
        Request::Sessions => send(Reply::Sessions(sessions(client).await?)).await,
        Request::EndSession { hash } => {
            client.invoke(&tl::functions::account::ResetAuthorization { hash }).await?;
        }
        Request::EndOthers => {
            client.invoke(&tl::functions::auth::ResetAuthorizations {}).await?;
        }
        Request::Privacy { key } => {
            let answer = client.invoke(&tl::functions::account::GetPrivacy { key: input_key(key) }).await?;
            send(privacy_reply(key, answer)).await;
        }
        Request::SetPrivacy { key, rules } => {
            // В списке чатов id человека совпадает с его id: годятся и свои адреса, и адреса списка.
            let rules = write_rules(&rules, |id| known(id).ok().map(Into::into))?;
            let answer = client.invoke(&tl::functions::account::SetPrivacy { key: input_key(key), rules }).await?;
            send(privacy_reply(key, answer)).await;
        }
        Request::Contacts => {
            let found = client.invoke(&tl::functions::contacts::GetContacts { hash: 0 }).await?;
            let mut list: Vec<Person> = match found {
                tl::enums::contacts::Contacts::Contacts(c) => c.users.into_iter().filter_map(user).filter(|(_, me)| !me).map(|(p, _)| p).collect(),
                tl::enums::contacts::Contacts::NotModified => Vec::new(),
            };
            list.sort_by_key(|p| p.name.to_lowercase());
            send(Reply::Contacts(list)).await;
        }
        Request::Blocked => send(Reply::Blocked(blocked(client).await?)).await,
        Request::Status { chat } => {
            let me = client.get_me().await?.raw;
            let peer = known(chat)?;
            let own = matches!(me, tl::enums::User::User(u) if u.id == chat);
            let answer = if own {
                None
            } else {
                let tl::enums::users::UserFull::Full(full) = client.invoke(&tl::functions::users::GetFullUser { id: peer.into() }).await?;
                let tl::enums::UserFull::Full(full) = full.full_user;
                Some(full.blocked)
            };
            send(Reply::Status { chat, blocked: answer }).await;
        }
        Request::Block { chat } => {
            client.invoke(&tl::functions::contacts::Block { my_stories_from: false, id: known(chat)?.into() }).await?;
            send(Reply::Status { chat, blocked: Some(true) }).await;
            send(Reply::Blocked(blocked(client).await?)).await;
        }
        Request::Unblock { id } => {
            client.invoke(&tl::functions::contacts::Unblock { my_stories_from: false, id: known(id)?.into() }).await?;
            send(Reply::Status { chat: id, blocked: Some(false) }).await;
            send(Reply::Blocked(blocked(client).await?)).await;
        }
    }
    Ok(())
}

/// Демо без аккаунта. `CIEL_DEMO_REFUSE=1` — изменения получают отказ.
pub(super) struct Demo {
    sessions: Vec<Session>,
    rules: HashMap<Key, Rules>,
    blocked: Vec<Person>,
    contacts: Vec<Person>,
    refuse: bool,
}

impl Default for Demo {
    fn default() -> Self {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let session = |hash: i64, app: &str, device: &str, region: &str, country: &str, ago: i64| Session {
            hash,
            current: hash == 0,
            app: app.into(),
            device: device.into(),
            region: region.into(),
            country: country.into(),
            ip: format!("203.0.113.{}", hash + 7),
            active: now - ago,
            incomplete: false,
        };
        let person = |id: i64, name: &str| Person { id, name: name.into() };
        let rules = |audience, allow: &[Who], deny: &[Who]| Rules { audience, allow: allow.to_vec(), deny: deny.to_vec(), extra: Vec::new() };
        Self {
            sessions: vec![
                session(0, "cielgram 0.1.0", "PC, Windows 11", "Белград", "Сербия", 0),
                session(1, "Telegram Android 12.1", "Pixel 9, Android 16", "Белград", "Сербия", 4_000),
                session(2, "Telegram Desktop 6.2", "Ноутбук, Windows 11", "Нови-Сад", "Сербия", 90_000),
                session(3, "Telegram Web 2.0", "Chrome, Linux", "Берлин", "Германия", 900_000),
            ],
            rules: HashMap::from([
                (Key::Phone, rules(Audience::Contacts, &[], &[Who::User(103)])),
                (Key::LastSeen, rules(Audience::Everybody, &[], &[])),
                (Key::Photo, rules(Audience::Everybody, &[], &[])),
                (Key::Forwards, rules(Audience::Nobody, &[Who::User(101), Who::Chat(2)], &[])),
                (Key::Calls, rules(Audience::Contacts, &[], &[])),
                (Key::Groups, rules(Audience::Contacts, &[Who::User(102)], &[])),
                (Key::Voice, rules(Audience::Everybody, &[], &[])),
                (Key::About, rules(Audience::Everybody, &[], &[])),
                (Key::Birthday, rules(Audience::Contacts, &[], &[])),
                (Key::FindByPhone, rules(Audience::Everybody, &[], &[])),
            ]),
            blocked: vec![person(201, "Спамер"), person(202, "Незнакомец")],
            contacts: vec![person(101, "Анна"), person(102, "Борис"), person(103, "Вера"), person(104, "Глеб")],
            refuse: std::env::var_os("CIEL_DEMO_REFUSE").is_some(),
        }
    }
}

impl Demo {
    fn names(&self) -> Vec<(Who, String)> {
        let mut names: Vec<_> = self.contacts.iter().map(|p| (Who::User(p.id), p.name.clone())).collect();
        names.push((Who::Chat(2), tr("Группа из демо", "Demo group").into()));
        names
    }

    pub(super) fn handle(&mut self, request: Request) -> Vec<Reply> {
        let refused = |area| Reply::Failed { area, error: explain("FLOOD_WAIT") };
        let privacy = |demo: &Demo, key: Key| Reply::Privacy { key, rules: demo.rules[&key].clone(), names: demo.names() };
        match request {
            Request::Sessions => vec![Reply::Sessions(self.sessions.clone())],
            Request::EndSession { .. } | Request::EndOthers if self.refuse => {
                vec![Reply::Failed { area: Area::Sessions, error: explain("FRESH_RESET_AUTHORISATION_FORBIDDEN") }, Reply::Sessions(self.sessions.clone())]
            }
            Request::EndSession { hash } => {
                self.sessions.retain(|s| s.hash != hash);
                vec![Reply::Sessions(self.sessions.clone())]
            }
            Request::EndOthers => {
                self.sessions.retain(|s| s.current);
                vec![Reply::Sessions(self.sessions.clone())]
            }
            Request::Privacy { key } => vec![privacy(self, key)],
            Request::SetPrivacy { key, .. } if self.refuse => vec![refused(Area::Privacy(key))],
            Request::SetPrivacy { key, rules } => {
                self.rules.insert(key, rules);
                vec![privacy(self, key)]
            }
            Request::Contacts => vec![Reply::Contacts(self.contacts.clone())],
            Request::Blocked => vec![Reply::Blocked(self.blocked.clone())],
            Request::Status { chat } => vec![Reply::Status { chat, blocked: Some(self.blocked.iter().any(|p| p.id == chat)) }],
            Request::Block { chat } if self.refuse => vec![refused(Area::Profile(chat))],
            Request::Block { chat } => {
                self.blocked.push(Person { id: chat, name: format!("Чат {chat}") });
                vec![Reply::Status { chat, blocked: Some(true) }, Reply::Blocked(self.blocked.clone())]
            }
            Request::Unblock { .. } if self.refuse => vec![refused(Area::Blocked)],
            Request::Unblock { id } => {
                self.blocked.retain(|p| p.id != id);
                vec![Reply::Status { chat: id, blocked: Some(false) }, Reply::Blocked(self.blocked.clone())]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_rules_survive_a_round_trip() {
        use tl::enums::PrivacyRule as R;
        let server = vec![
            tl::types::PrivacyValueAllowUsers { users: vec![1] }.into(),
            tl::types::PrivacyValueAllowChatParticipants { chats: vec![2] }.into(),
            R::PrivacyValueAllowPremium,
            tl::types::PrivacyValueDisallowUsers { users: vec![3] }.into(),
            R::PrivacyValueAllowContacts,
        ];
        let rules = read_rules(server);
        assert_eq!(rules, Rules { audience: Audience::Contacts, allow: vec![Who::User(1), Who::Chat(2)], deny: vec![Who::User(3)], extra: vec![Extra::Premium] });
        let person = |id| Some(tl::types::InputUser { user_id: id, access_hash: 5 }.into());
        let sent = write_rules(&rules, person).unwrap();
        assert_eq!(sent.len(), 5);
        assert!(matches!(sent.last(), Some(tl::enums::InputPrivacyRule::InputPrivacyValueAllowContacts)));
    }

    #[test]
    fn unknown_person_stops_the_change() {
        let rules = Rules::default().with(Who::User(1), true);
        assert!(write_rules(&rules, |_| None).is_err());
    }
}
