//! Опросы: перевод из ответов Telegram, голосование, остановка, создание и демо.

use crate::lang::tr;
use std::collections::HashMap;

use anyhow::Context as _;
use grammers_client::{Client, message::InputMessage, tl};
use grammers_session::types::{PeerKind, PeerRef};

use super::{Refs, Tx, to_msg};
use crate::model::Event;
use crate::poll::{Draft, Poll, PollOption, Reply, Request, Results, Tally};

fn plain(t: &tl::enums::TextWithEntities) -> String {
    let tl::enums::TextWithEntities::Entities(t) = t;
    t.text.clone()
}

fn rich(text: &str) -> tl::enums::TextWithEntities {
    tl::types::TextWithEntities { text: text.to_string(), entities: Vec::new() }.into()
}

fn describe(p: &tl::types::Poll) -> Poll {
    Poll {
        id: p.id,
        hash: p.hash,
        question: plain(&p.question),
        options: p
            .answers
            .iter()
            .filter_map(|a| match a {
                tl::enums::PollAnswer::Answer(a) => {
                    Some(PollOption { text: plain(&a.text), data: a.option.clone(), ..Default::default() })
                }
                tl::enums::PollAnswer::InputPollAnswer(_) => None,
            })
            .collect(),
        voters: 0,
        closed: p.closed,
        public: p.public_voters,
        multiple: p.multiple_choice,
        quiz: p.quiz,
        revoting_disabled: p.revoting_disabled,
        hide_results: p.hide_results_until_close,
        shuffle: p.shuffle_answers,
        creator: p.creator,
        solution: String::new(),
        partial: false,
    }
}

fn results(r: &tl::types::PollResults) -> Results {
    Results {
        min: r.min,
        total: r.total_voters,
        list: r.results.as_ref().map(|list| {
            list.iter()
                .map(|v| {
                    let tl::enums::PollAnswerVoters::Voters(v) = v;
                    Tally { data: v.option.clone(), voters: v.voters, chosen: v.chosen, correct: v.correct }
                })
                .collect()
        }),
        solution: r.solution.clone(),
    }
}

/// Опрос из сообщения.
pub(super) fn from_media(p: &grammers_client::media::Poll) -> Poll {
    let mut poll = describe(&p.raw);
    poll.apply(&results(&p.raw_results));
    poll.partial = p.raw_results.min;
    poll
}

/// Обновление опроса из потока событий.
pub(super) fn event(u: &tl::enums::Update) -> Option<Event> {
    let tl::enums::Update::MessagePoll(u) = u else { return None };
    let tl::enums::PollResults::Results(r) = &u.results;
    let poll = u.poll.as_ref().map(|p| {
        let tl::enums::Poll::Poll(p) = p;
        Box::new(describe(p))
    });
    Some(Event::Poll(Reply::Update { poll_id: u.poll_id, poll, results: results(r) }))
}

/// Ответ на голосование приходит тем же обновлением, но мимо общего потока: разбираем сами.
async fn forward_updates(tx: &Tx, updates: tl::enums::Updates) {
    let list = match updates {
        tl::enums::Updates::Updates(u) => u.updates,
        tl::enums::Updates::Combined(u) => u.updates,
        tl::enums::Updates::UpdateShort(u) => vec![u.update],
        _ => Vec::new(),
    };
    for ev in list.iter().filter_map(event) {
        let _ = tx.send(ev).await;
    }
}

fn explain(error: &str) -> String {
    let known = [
        ("MESSAGE_POLL_CLOSED", tr("опрос уже завершён", "the poll is already closed")),
        ("POLL_CLOSED", tr("опрос уже завершён", "the poll is already closed")),
        ("REVOTE_NOT_ALLOWED", tr("в этом опросе нельзя менять голос", "this poll does not allow changing the vote")),
        ("COUNTRY", tr("голосовать могут только люди из некоторых стран", "only people from certain countries can vote")),
        ("SUBSCRIBER", tr("голосовать могут только давние подписчики", "only long-standing subscribers can vote")),
        ("CHAT_SEND_POLL_FORBIDDEN", tr("в этом чате нельзя создавать опросы", "polls are not allowed in this chat")),
        ("CHAT_WRITE_FORBIDDEN", tr("в этот чат нельзя писать", "you cannot write in this chat")),
        ("CHAT_ADMIN_REQUIRED", tr("у вас нет прав на это действие", "you have no permission to do this")),
        ("FLOOD_WAIT", tr("Telegram просит подождать: слишком много запросов", "Telegram asks to wait: too many requests")),
    ];
    known.iter().find(|(code, _)| error.contains(code)).map_or_else(|| error.to_string(), |(_, text)| text.to_string())
}

pub(super) async fn run(client: &Client, tx: &Tx, refs: &Refs, request: Request) {
    let peer = |chat: i64| refs.lock().ok().and_then(|r| r.get(&chat).copied()).context(tr("чат не найден", "chat not found"));
    let reply = match request {
        Request::CanCreate { chat } => {
            // Не узнали — пункта в меню просто нет.
            let Ok(peer) = peer(chat) else { return };
            let Ok((allowed, channel)) = can_create(client, peer).await else { return };
            Reply::CanCreate { chat, allowed, channel }
        }
        Request::Vote { chat, id, options } => {
            let done = async {
                let (target, msg_id) = super::migrated::route(client, chat, peer(chat)?, id).await?;
                let updates = client
                    .invoke(&tl::functions::messages::SendVote { peer: target.into(), msg_id, options })
                    .await?;
                forward_updates(tx, updates).await;
                anyhow::Ok(())
            };
            Reply::Done { chat, id, error: done.await.err().map(|e| explain(&e.to_string())) }
        }
        Request::Refresh { chat, polls } => {
            let Ok(peer) = peer(chat) else { return };
            for (id, hash) in polls {
                let Ok((target, msg_id)) = super::migrated::route(client, chat, peer, id).await else { continue };
                let request = tl::functions::messages::GetPollResults { peer: target.into(), msg_id, poll_hash: hash };
                // Это фоновое уточнение: об отказе сообщать незачем.
                match client.invoke(&request).await {
                    Ok(updates) => forward_updates(tx, updates).await,
                    Err(_) => break,
                }
            }
            return;
        }
        Request::Stop { chat, id } => {
            let done = async {
                let (target, msg_id) = super::migrated::route(client, chat, peer(chat)?, id).await?;
                let updates = stop(client, target, msg_id).await?;
                forward_updates(tx, updates).await;
                anyhow::Ok(())
            };
            Reply::Done { chat, id, error: done.await.err().map(|e| explain(&e.to_string())) }
        }
        Request::Voters { chat, id } => {
            let votes = async {
                let (target, msg_id) = super::migrated::route(client, chat, peer(chat)?, id).await?;
                voters(client, target, msg_id).await
            };
            Reply::Voters { chat, id, votes: votes.await.map_err(|e| explain(&e.to_string())) }
        }
        Request::Create { chat, draft, reply_to } => {
            let sent = async {
                let message = InputMessage::new().media(input(&draft)).reply_to(reply_to);
                let m = client.send_message(peer(chat)?, message).await?;
                anyhow::Ok(to_msg(&m))
            };
            match sent.await {
                Ok(m) => {
                    let _ = tx.send(Event::New(m)).await;
                    Reply::Created { chat, error: None }
                }
                Err(e) => Reply::Created { chat, error: Some(explain(&e.to_string())) },
            }
        }
    };
    let _ = tx.send(Event::Poll(reply)).await;
}

/// Можно ли создавать опросы и канал ли это (в каналах голосование всегда анонимное).
/// Как в Telegram: в «Избранном», в чатах с ботами, в группах и каналах — не в личных чатах с людьми.
async fn can_create(client: &Client, peer: PeerRef) -> anyhow::Result<(bool, bool)> {
    let banned = |r: &Option<tl::enums::ChatBannedRights>| {
        matches!(r, Some(tl::enums::ChatBannedRights::Rights(r)) if r.send_polls || r.send_messages || r.send_media)
    };
    let found = match peer.id.kind() {
        PeerKind::User => {
            let users = client.invoke(&tl::functions::users::GetUsers { id: vec![peer.into()] }).await?;
            let ok = users.iter().any(|u| matches!(u, tl::enums::User::User(u) if u.is_self || (u.bot && !u.support)));
            return Ok((ok, false));
        }
        PeerKind::Channel => client.invoke(&tl::functions::channels::GetChannels { id: vec![peer.into()] }).await?,
        PeerKind::Chat => {
            let id = peer.id.bare_id().context("chat id")?;
            client.invoke(&tl::functions::messages::GetChats { id: vec![id] }).await?
        }
    };
    let chats = match found {
        tl::enums::messages::Chats::Chats(c) => c.chats,
        tl::enums::messages::Chats::Slice(c) => c.chats,
    };
    Ok(match chats.into_iter().next() {
        Some(tl::enums::Chat::Chat(c)) => {
            (!c.left && !c.deactivated && (c.creator || c.admin_rights.is_some() || !banned(&c.default_banned_rights)), false)
        }
        Some(tl::enums::Chat::Channel(c)) if c.broadcast => {
            let posts = matches!(&c.admin_rights, Some(tl::enums::ChatAdminRights::Rights(r)) if r.post_messages);
            (!c.left && (c.creator || posts), true)
        }
        Some(tl::enums::Chat::Channel(c)) => {
            let free = c.creator || c.admin_rights.is_some() || (!banned(&c.default_banned_rights) && !banned(&c.banned_rights));
            (!c.left && free, false)
        }
        _ => (false, false),
    })
}

fn input(d: &Draft) -> tl::enums::InputMedia {
    let answers = d
        .options
        .iter()
        .map(|o| tl::types::InputPollAnswer { text: rich(o), media: None }.into())
        .collect();
    // Номер опроса назначает Telegram, но поле должно быть своим у каждого.
    let id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |t| t.as_nanos() as i64);
    let poll = tl::types::Poll {
        id,
        closed: false,
        public_voters: !d.anonymous,
        multiple_choice: d.multiple,
        quiz: d.quiz,
        open_answers: false,
        revoting_disabled: !d.revoting || d.quiz,
        shuffle_answers: d.shuffle,
        hide_results_until_close: d.hide_results,
        creator: false,
        subscribers_only: false,
        question: rich(&d.question),
        answers,
        close_period: None,
        close_date: None,
        countries_iso2: None,
        hash: 0,
    };
    media(poll, d.quiz.then(|| d.correct.iter().map(|&i| i as i32).collect()), Some(d.solution.clone()), Vec::new())
}

fn media(
    poll: tl::types::Poll,
    correct_answers: Option<Vec<i32>>,
    solution: Option<String>,
    entities: Vec<tl::enums::MessageEntity>,
) -> tl::enums::InputMedia {
    let solution = solution.filter(|s| !s.is_empty());
    tl::enums::InputMedia::Poll(Box::new(tl::types::InputMediaPoll {
        poll: tl::enums::Poll::Poll(poll),
        correct_answers,
        attached_media: None,
        solution_entities: solution.is_some().then_some(entities),
        solution,
        solution_media: None,
    }))
}

/// Остановить опрос: отправить его же с пометкой «завершён».
async fn stop(client: &Client, peer: PeerRef, id: i32) -> anyhow::Result<tl::enums::Updates> {
    let m = client
        .get_messages_by_id(peer, &[id])
        .await?
        .into_iter()
        .flatten()
        .next()
        .context(tr("сообщение не найдено", "message not found"))?;
    let Some(grammers_client::media::Media::Poll(found)) = m.media() else {
        anyhow::bail!(tr("это не опрос", "this is not a poll"));
    };
    let mut poll = found.raw.clone();
    let r = &found.raw_results;
    let correct = poll.quiz.then(|| {
        let right: Vec<&Vec<u8>> = r
            .results
            .iter()
            .flatten()
            .filter_map(|v| {
                let tl::enums::PollAnswerVoters::Voters(v) = v;
                v.correct.then_some(&v.option)
            })
            .collect();
        poll.answers
            .iter()
            .enumerate()
            .filter(|(_, a)| matches!(a, tl::enums::PollAnswer::Answer(a) if right.contains(&&a.option)))
            .map(|(i, _)| i as i32)
            .collect()
    });
    poll.closed = true;
    poll.creator = false;
    poll.hash = 0;
    poll.answers = poll
        .answers
        .iter()
        .map(|a| tl::types::InputPollAnswer { text: a.text(), media: None }.into())
        .collect();
    let media = media(poll, correct, r.solution.clone(), r.solution_entities.clone().unwrap_or_default());
    Ok(client
        .invoke(&tl::functions::messages::EditMessage {
            no_webpage: false,
            invert_media: false,
            peer: peer.into(),
            id,
            message: None,
            media: Some(media),
            reply_markup: None,
            entities: None,
            schedule_date: None,
            schedule_repeat_period: None,
            quick_reply_shortcut_id: None,
            rich_message: None,
        })
        .await?)
}

/// Первые сто голосов с именами.
async fn voters(client: &Client, peer: PeerRef, id: i32) -> anyhow::Result<Vec<(Vec<u8>, String)>> {
    let tl::enums::messages::VotesList::List(list) = client
        .invoke(&tl::functions::messages::GetPollVotes { peer: peer.into(), id, option: None, offset: None, limit: 100 })
        .await?;
    let mut names: HashMap<i64, String> = HashMap::new();
    for u in &list.users {
        if let tl::enums::User::User(u) = u {
            let name = [u.first_name.as_deref(), u.last_name.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" ");
            names.insert(u.id, name);
        }
    }
    for c in &list.chats {
        match c {
            tl::enums::Chat::Channel(c) => names.insert(c.id, c.title.clone()),
            tl::enums::Chat::Chat(c) => names.insert(c.id, c.title.clone()),
            _ => None,
        };
    }
    let mut out = Vec::new();
    for vote in list.votes {
        let (who, options) = match vote {
            tl::enums::MessagePeerVote::Vote(v) => (v.peer, vec![v.option]),
            tl::enums::MessagePeerVote::Multiple(v) => (v.peer, v.options),
            tl::enums::MessagePeerVote::InputOption(_) => continue,
        };
        let who = match who {
            tl::enums::Peer::User(p) => p.user_id,
            tl::enums::Peer::Chat(p) => p.chat_id,
            tl::enums::Peer::Channel(p) => p.channel_id,
        };
        let name = names.get(&who).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| tr("Без имени", "No name").into());
        out.extend(options.into_iter().map(|o| (o, name.clone())));
    }
    Ok(out)
}

/// Опросы демо-режима: голоса считаются на месте.
#[derive(Default)]
pub(super) struct Demo {
    polls: HashMap<(i64, i32), Poll>,
    sent: i32,
}

/// Номера демо-сообщений, которые становятся опросами при `CIEL_DEMO_POLLS=1`.
pub(super) const DEMO_IDS: [i32; 4] = [27, 28, 29, 30];

fn sample(id: i32) -> Poll {
    let poll = |question: &str, options: &[(&str, i32)]| Poll {
        id: i64::from(id),
        question: question.into(),
        options: options
            .iter()
            .enumerate()
            .map(|(i, (text, voters))| PollOption { text: (*text).into(), data: vec![i as u8], voters: *voters, ..Default::default() })
            .collect(),
        voters: options.iter().map(|o| o.1).sum(),
        ..Default::default()
    };
    match id {
        27 => poll("Когда созвон?", &[("Сегодня вечером", 4), ("Завтра утром", 2), ("На выходных", 1)]),
        28 => Poll {
            multiple: true,
            public: true,
            ..poll("Что добавить в следующую версию? Можно выбрать несколько.", &[("Опросы", 5), ("Звонки", 3), ("Истории", 1), ("Ничего не надо, и так хорошо", 0)])
        },
        29 => Poll { quiz: true, ..poll("Сколько будет 7 × 8?", &[("54", 1), ("56", 6), ("64", 0)]) },
        _ => {
            let mut p = poll("Старый опрос: где собираемся?", &[("У Саши", 3), ("В парке", 5)]);
            p.closed = true;
            p.options[1].chosen = true;
            p
        }
    }
}

impl Demo {
    pub(super) fn poll(&mut self, chat: i64, id: i32) -> Poll {
        self.polls.entry((chat, id)).or_insert_with(|| sample(id)).clone()
    }

    fn update(p: &Poll) -> Event {
        let list = p
            .options
            .iter()
            .map(|o| Tally { data: o.data.clone(), voters: Some(o.voters), chosen: o.chosen, correct: o.correct })
            .collect();
        let results = Results { min: false, total: Some(p.voters), list: Some(list), solution: (!p.solution.is_empty()).then(|| p.solution.clone()) };
        let mut shape = p.clone();
        shape.solution.clear();
        Event::Poll(Reply::Update { poll_id: p.id, poll: Some(Box::new(shape)), results })
    }

    pub(super) fn handle(&mut self, request: Request) -> Vec<Event> {
        let done = |chat, id| Event::Poll(Reply::Done { chat, id, error: None });
        match request {
            Request::CanCreate { chat } => {
                // Чётные чаты демо — группы.
                vec![Event::Poll(Reply::CanCreate { chat, allowed: chat % 2 == 0, channel: false })]
            }
            Request::Vote { chat, id, options } => {
                let Some(p) = self.polls.get_mut(&(chat, id)) else { return vec![done(chat, id)] };
                for o in &mut p.options {
                    let now = options.contains(&o.data);
                    o.voters += i32::from(now) - i32::from(o.chosen);
                    o.chosen = now;
                }
                p.voters += if options.is_empty() { -1 } else { 1 };
                if p.quiz {
                    for o in &mut p.options {
                        o.correct = o.data == [1];
                    }
                    p.solution = "7 × 8 = 56. Легко запомнить по порядку: 5, 6, 7, 8.".into();
                }
                vec![Self::update(p), done(chat, id)]
            }
            Request::Stop { chat, id } => {
                let Some(p) = self.polls.get_mut(&(chat, id)) else { return vec![done(chat, id)] };
                p.closed = true;
                vec![Self::update(p), done(chat, id)]
            }
            Request::Refresh { .. } => Vec::new(),
            Request::Voters { chat, id } => {
                let p = self.poll(chat, id);
                let names = ["Анна", "Борис", "Вера", "Глеб", "Даша"];
                let votes = p
                    .options
                    .iter()
                    .flat_map(|o| names.iter().take(o.voters.clamp(0, 5) as usize).map(|n| (o.data.clone(), n.to_string())))
                    .collect();
                vec![Event::Poll(Reply::Voters { chat, id, votes: Ok(votes) })]
            }
            Request::Create { chat, draft, reply_to } => {
                self.sent += 1;
                let id = 2000 + self.sent;
                let mut p = Poll {
                    id: i64::from(id),
                    question: draft.question,
                    options: draft.options.iter().enumerate().map(|(i, t)| PollOption { text: t.clone(), data: vec![i as u8], ..Default::default() }).collect(),
                    public: !draft.anonymous,
                    multiple: draft.multiple,
                    quiz: draft.quiz,
                    revoting_disabled: !draft.revoting,
                    shuffle: draft.shuffle,
                    hide_results: draft.hide_results,
                    creator: true,
                    ..Default::default()
                };
                p.voters = 0;
                self.polls.insert((chat, id), p.clone());
                let mut m = super::demo_msg(chat, id);
                (m.outgoing, m.reply_to) = (true, reply_to);
                m.media = Some(super::poll_media(p));
                vec![Event::New(m), Event::Poll(Reply::Created { chat, error: None })]
            }
        }
    }
}
