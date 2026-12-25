//! Неоткрытые аккаунты: лёгкий поток, который только слушает новые сообщения, чтобы о них
//! сообщить и посчитать непрочитанные. Историю не читает, ничего не помечает прочитанным и
//! своих файлов не пишет, кроме состояния обновлений внутри сессии этого аккаунта и фото
//! написавшего для уведомления.
//! Перед открытием аккаунта его поток останавливается: файл сессии нужен окну.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use grammers_client::{Client, update::Update};
use grammers_mtsender::{SenderPool, UpdatesConfiguration};
use grammers_session::storages::SqliteSession;

use super::{Stopper, fetch_photo, load_json, name_of, raw_event, setting};
use crate::calls::engine::Update as Call;
use crate::filters::Filters;
use crate::lang::tr;
use crate::model::{Chat, ChatKind, Event};
use crate::notify::{Rules, Scope};

/// Старше этого сообщение только считается: после долгого перерыва их приходит пачка.
const FRESH: i64 = 120;

pub enum Watch {
    /// Сколько непрочитанных в чатах со звуком.
    Unread(u32),
    Message { id: i64, chat: String, text: String },
    /// Звонят: сигнала здесь нет, только уведомление. `call` отдают открывающему аккаунт.
    Ringing { user: i64, name: String, call: Call },
    /// Звонок кончился, так и не открытый.
    Missed { call: i64 },
}

/// Что из обновления о звонке стоит передать окну. Старое после перерыва не в счёт.
fn call_news(update: Call, now: i64, name: impl Fn(i64) -> String) -> Option<Watch> {
    match update {
        Call::Requested { user, date, .. } if now - date < FRESH => Some(Watch::Ringing { user, name: name(user), call: update }),
        Call::Discarded { id, .. } => Some(Watch::Missed { call: id }),
        _ => None,
    }
}

struct Info {
    name: String,
    muted: bool,
    archived: bool,
    unread: u32,
    top: i32,
}

/// Счётчики чатов: начинаются с кэша списка этого аккаунта.
#[derive(Default)]
struct Counter(HashMap<i64, Info>);

impl Counter {
    fn new(chats: Vec<Chat>) -> Self {
        Self(chats.into_iter().map(|c| (c.id, Info { name: c.name, muted: c.muted, archived: c.archived, unread: c.unread.max(0) as u32, top: c.top })).collect())
    }

    fn mute(&mut self, changed: &[(i64, bool)]) {
        for (chat, muted) in changed {
            if let Some(c) = self.0.get_mut(chat) {
                c.muted = *muted;
            }
        }
    }

    /// Входящее сообщение. Возвращает имя чата, если о нём стоит сообщить: у чата есть звук
    /// или в сообщении упомянули меня.
    fn incoming(&mut self, chat: i64, id: i32, name: &str, mentioned: bool, quiet: bool) -> Option<String> {
        let info = self.0.entry(chat).or_insert_with(|| Info { name: name.to_string(), muted: quiet, archived: false, unread: 0, top: 0 });
        if id <= info.top {
            return None;
        }
        info.top = id;
        info.unread += 1;
        (!info.muted || mentioned).then(|| info.name.clone())
    }

    fn apply(&mut self, event: &Event) {
        match *event {
            Event::ReadInbox { chat, unread, .. } => {
                if let Some(c) = self.0.get_mut(&chat) {
                    c.unread = unread.max(0) as u32;
                }
            }
            Event::ChatFlags { chat, muted, archived, .. } => {
                if let Some(c) = self.0.get_mut(&chat) {
                    c.muted = muted.unwrap_or(c.muted);
                    c.archived = archived.unwrap_or(c.archived);
                }
            }
            _ => {}
        }
    }

    fn total(&self) -> u32 {
        self.0.values().filter(|c| !c.muted && !c.archived).map(|c| c.unread).sum()
    }
}

/// Слушает аккаунт из папки `dir`. Поток кончается по `Stopper` или если аккаунт не открыть.
pub fn watch(root: PathBuf, dir: PathBuf) -> (async_channel::Receiver<Watch>, Stopper) {
    let (tx, rx) = async_channel::unbounded();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("tg-watch".into())
        .spawn(move || {
            if let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() {
                // Ошибки не показываем: открытый аккаунт работает и без соседей.
                rt.block_on(listen(root, dir, tx, stop_rx));
                drop(rt);
            }
            let _ = done_tx.send(());
        })
        .ok();
    (rx, Stopper { stop: stop_tx, done: done_rx })
}

async fn listen(root: PathBuf, dir: PathBuf, tx: async_channel::Sender<Watch>, mut stop: tokio::sync::oneshot::Receiver<()>) {
    let session_file = dir.join(crate::accounts::SESSION);
    // Пустой файл сессии не создаём.
    if !session_file.is_file() {
        return;
    }
    let (Some(api_id), Some(_)) = (setting(&root, "TG_ID").and_then(|i| i.parse::<i32>().ok()), setting(&root, "TG_HASH")) else {
        return;
    };
    let mut counter = Counter::new(load_json(&dir.join("chats.json")).unwrap_or_default());
    let mut rules: Rules = load_json(&dir.join(super::live::NOTIFY_FILE)).unwrap_or_default();
    counter.mute(&rules.all(now_secs()));
    rules.changes(now_secs());
    let _ = tx.send(Watch::Unread(counter.total())).await;
    let Ok(session) = SqliteSession::open(&session_file).await else { return };
    let session = Arc::new(session);
    // Тот же прокси, что и у открытого аккаунта. Не вышло его поднять — не подключаемся вовсе.
    let Ok(params) = super::connection_params(&session).await else { return };
    let SenderPool { runner, updates, handle } = SenderPool::with_configuration(session, api_id, params);
    let client = Client::new(handle);
    tokio::spawn(runner.run());

    // Без связи ждём и пробуем снова; выход из аккаунта на сервере заканчивает поток.
    loop {
        let authorized = tokio::select! {
            _ = &mut stop => return,
            a = client.is_authorized() => a,
        };
        match authorized {
            Ok(true) => break,
            Ok(false) => return,
            Err(_) => tokio::select! {
                _ = &mut stop => return,
                _ = tokio::time::sleep(Duration::from_secs(30)) => {}
            },
        }
    }
    // Фото неоткрытого аккаунта, если его ещё не скачали: по нему он узнаётся в списке.
    {
        let (client, dir) = (client.clone(), dir.clone());
        tokio::spawn(async move {
            let _ = super::me::keep_photo(&client, &dir).await;
        });
    }
    let Ok(mut stream) = client.stream_updates(updates, UpdatesConfiguration { catch_up: true }).await else { return };
    let filters = Filters::load(Some(root.join("filters.json")));
    let mut save = tokio::time::interval(Duration::from_secs(3));
    save.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let avatars = dir.join("avatars");
    let _ = std::fs::create_dir_all(&avatars);
    // Чьи фото уже качаются для уведомлений.
    let mut asked = HashSet::new();
    let gate = Arc::new(tokio::sync::Semaphore::new(2));
    loop {
        tokio::select! {
            biased;
            _ = &mut stop => break,
            update = stream.next() => {
                let before = counter.total();
                counter.mute(&rules.changes(now_secs()));
                match update {
                    Ok(Update::NewMessage(m)) if !m.outgoing() && m.action().is_none() => {
                        let chat = m.peer_id().bot_api_dialog_id_unchecked();
                        let name = m.peer().map(name_of).unwrap_or_default();
                        let kind = match m.peer() {
                            Some(grammers_client::peer::Peer::Channel(_)) => ChatKind::Channel,
                            Some(grammers_client::peer::Peer::User(_)) => ChatKind::NonContact,
                            _ => ChatKind::Group,
                        };
                        // Чата ещё нет в кэше списка: звук берём из настроек.
                        let quiet = rules.newcomer(chat, Scope::of(kind), now_secs());
                        if !filters.matches(chat, m.text()) {
                            if let Some(name) = counter.incoming(chat, m.id(), &name, m.mentioned(), quiet.unwrap_or(false)) {
                                if now_secs() - m.date().as_second() < FRESH {
                                    let text = if m.text().is_empty() { tr("Вложение", "Attachment").to_string() } else { m.text().chars().take(120).collect() };
                                    let _ = tx.send(Watch::Message { id: chat, chat: name, text }).await;
                                    let path = avatars.join(format!("{chat}.jpg"));
                                    if let Some(peer) = m.peer().filter(|_| !path.is_file() && asked.insert(chat)) {
                                        let (client, peer, gate) = (client.clone(), peer.clone(), gate.clone());
                                        tokio::spawn(async move {
                                            let _ = fetch_photo(&client, &peer, &path, &gate, Duration::ZERO).await;
                                        });
                                    }
                                }
                            }
                        }
                    }
                    Ok(Update::Raw(r)) => {
                        let caller = |user| counter.0.get(&user).map(|c| c.name.clone()).unwrap_or_default();
                        if let Some(news) = super::calls::update(&r.raw).and_then(|u| call_news(u, now_secs(), caller)) {
                            let _ = tx.send(news).await;
                        }
                        if let Some(changed) = rules.apply(&r.raw, now_secs()) {
                            counter.mute(&changed);
                        }
                        if let Some(event) = raw_event(&r.raw) {
                            counter.apply(&event);
                        }
                    }
                    Ok(_) => {}
                    Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
                }
                if counter.total() != before {
                    let _ = tx.send(Watch::Unread(counter.total())).await;
                }
            }
            _ = save.tick() => {
                let before = counter.total();
                counter.mute(&rules.changes(now_secs()));
                if counter.total() != before {
                    let _ = tx.send(Watch::Unread(counter.total())).await;
                }
                let _ = stream.sync_update_state().await;
            }
        }
    }
    let _ = stream.sync_update_state().await;
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_only_new_unmuted_messages() {
        let chat = |id, muted, unread, top| Chat { id, name: format!("чат {id}"), last_text: String::new(), last_date: 0, unread, kind: crate::model::ChatKind::Group, read_outbox: 0, username: String::new(), pinned: false, muted, archived: false, unread_mark: false, forum: false, top };
        let mut c = Counter::new(vec![chat(1, false, 2, 10), chat(2, true, 5, 10)]);
        assert_eq!(c.total(), 2);
        // Уже учтённое в списке не считается.
        assert_eq!(c.incoming(1, 10, "x", false, false), None);
        assert_eq!(c.incoming(1, 11, "x", false, false).as_deref(), Some("чат 1"));
        assert_eq!(c.incoming(2, 11, "x", false, false), None);
        assert_eq!(c.incoming(3, 1, "новый", false, false).as_deref(), Some("новый"));
        assert_eq!(c.total(), 4);
        c.apply(&Event::ReadInbox { chat: 1, unread: 0, max: 0 });
        c.apply(&Event::ChatFlags { chat: 3, muted: Some(true), archived: None, unread_mark: None });
        assert_eq!(c.total(), 0);
    }

    #[test]
    fn mentions_and_expired_mutes_are_heard() {
        let chat = |id, muted| Chat { id, name: format!("чат {id}"), last_text: String::new(), last_date: 0, unread: 1, kind: crate::model::ChatKind::Group, read_outbox: 0, username: String::new(), pinned: false, muted, archived: false, unread_mark: false, forum: false, top: 1 };
        let mut c = Counter::new(vec![chat(1, true), chat(2, true)]);
        assert_eq!(c.incoming(1, 2, "x", true, false).as_deref(), Some("чат 1"));
        assert_eq!(c.total(), 0);
        c.mute(&[(1, false)]);
        assert_eq!(c.total(), 2);
    }

    #[test]
    fn a_fresh_call_is_reported_and_an_old_one_is_not() {
        let call = |date| Call::Requested { peer: crate::calls::engine::Peer { id: 9, access_hash: 1 }, user: 5, g_a_hash: Vec::new(), video: false, date };
        let name = |user| format!("человек {user}");
        assert!(matches!(call_news(call(1000), 1010, name), Some(Watch::Ringing { user: 5, name, .. }) if name == "человек 5"));
        assert!(call_news(call(1000), 1000 + FRESH, name).is_none());
        let over = Call::Discarded { id: 9, why: crate::calls::engine::Why::Missed };
        assert!(matches!(call_news(over, 1010, name), Some(Watch::Missed { call: 9 })));
    }

    #[test]
    fn background_account_goes_through_the_proxy() {
        let root = std::env::temp_dir().join(format!("cielgram-proxy-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("config.txt"), "TG_ID=1\nTG_HASH=test\n").unwrap();
        std::fs::write(root.join(crate::accounts::SESSION), "").unwrap();
        // Вместо прокси — свой порт: фоновый поток должен прийти на него.
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        proxy.set_nonblocking(true).unwrap();
        let port = proxy.local_addr().unwrap().port();
        let before = crate::settings::proxy();
        crate::settings::set_proxy(format!("tg://proxy?server=127.0.0.1&port={port}&secret=00112233445566778899aabbccddeeff"));
        let (_events, stopper) = watch(root.clone(), root.clone());
        let started = std::time::Instant::now();
        let mut reached = false;
        while !reached && started.elapsed() < Duration::from_secs(20) {
            reached = proxy.accept().is_ok();
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(stopper);
        crate::settings::set_proxy(before);
        let _ = std::fs::remove_dir_all(&root);
        assert!(reached, "the background account did not connect to the proxy");
    }
}
