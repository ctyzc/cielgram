//! Боты на стороне Telegram: разбор разметки, нажатия кнопок, список команд.

use anyhow::Context as _;
use grammers_client::{Client, tl};
use grammers_session::types::{PeerKind, PeerRef};

use super::{Refs, Tx, miniapp};
use crate::{
    bots::{Action, Answer, BotChat, Button, Command, Keyboard, Markup, Reply, Request, Tint, Why, url_action},
    lang::tr,
    model::{Chat, ChatKind, Cmd, Event, Msg, Span, SpanKind},
};

fn tint(style: Option<tl::enums::KeyboardButtonStyle>) -> Option<Tint> {
    let tl::enums::KeyboardButtonStyle::Style(s) = style?;
    match () {
        _ if s.bg_primary => Some(Tint::Primary),
        _ if s.bg_danger => Some(Tint::Danger),
        _ if s.bg_success => Some(Tint::Success),
        _ => None,
    }
}

fn inline_button(b: tl::enums::KeyboardInlineButton) -> Button {
    use tl::enums::InlineButtonType as T;
    let tl::enums::KeyboardInlineButton::Button(b) = b;
    let action = match b.r#type {
        T::Url(x) => url_action(x.url),
        // Вход на сайт через бота не делаем: ссылка открывается как обычная.
        T::UrlAuth(x) => url_action(x.url),
        T::Callback(x) if x.requires_password => Action::Unsupported(Why::Password),
        T::Callback(x) => Action::Callback(x.data),
        T::Copy(x) => Action::Copy(x.copy_text),
        T::UserProfile(x) => Action::Profile(x.user_id),
        T::Disabled => Action::Disabled,
        T::WebView(x) => Action::WebApp(x.url),
        T::Game => Action::Unsupported(Why::Game),
        T::Buy => Action::Unsupported(Why::Payment),
        T::SwitchInline(_) => Action::Unsupported(Why::SwitchInline),
        _ => Action::Unsupported(Why::Other),
    };
    Button { text: b.text, action, tint: tint(b.style) }
}

fn keyboard_button(b: tl::enums::KeyboardButton) -> Button {
    use tl::enums::ButtonType as T;
    let tl::enums::KeyboardButton::Button(b) = b;
    let action = match b.r#type {
        T::Default => Action::Send,
        T::RequestPhone => Action::Unsupported(Why::Phone),
        T::RequestGeoLocation => Action::Unsupported(Why::Location),
        T::RequestPoll(_) => Action::Unsupported(Why::Poll),
        T::RequestPeer(_) | T::InputButtonTypeRequestPeer(_) => Action::Unsupported(Why::Peer),
        T::SimpleWebView(x) => Action::WebApp(x.url),
    };
    Button { text: b.text, action, tint: tint(b.style) }
}

/// `concerns_me`: сообщение упоминает меня или отвечает мне — только тогда «выборочная»
/// разметка в группе адресована мне.
fn convert(markup: tl::enums::ReplyMarkup, concerns_me: bool) -> Option<Markup> {
    use tl::enums::ReplyMarkup as R;
    Some(match markup {
        R::ReplyInlineMarkup(m) => Markup::Inline(
            m.rows
                .into_iter()
                .map(|row| {
                    let tl::enums::KeyboardInlineButtonRow::Row(row) = row;
                    row.buttons.into_iter().map(inline_button).collect()
                })
                .collect(),
        ),
        R::ReplyKeyboardMarkup(m) if !m.selective || concerns_me => Markup::Keyboard(Keyboard {
            rows: m
                .rows
                .into_iter()
                .map(|row| {
                    let tl::enums::KeyboardButtonRow::Row(row) = row;
                    row.buttons.into_iter().map(keyboard_button).collect()
                })
                .collect(),
            single_use: m.single_use,
            placeholder: m.placeholder.unwrap_or_default(),
        }),
        R::ReplyKeyboardHide(m) if !m.selective || concerns_me => Markup::Hide,
        R::ReplyKeyboardForceReply(m) if !m.selective || concerns_me => Markup::ForceReply,
        _ => return None,
    })
}

pub(super) fn markup(m: &grammers_client::message::Message) -> Option<Box<Markup>> {
    let concerns_me = matches!(&m.raw, tl::enums::Message::Message(x) if x.mentioned);
    convert(m.reply_markup()?, concerns_me).map(Box::new)
}

/// Отказы бота и Telegram по-человечески.
fn explain(error: &str) -> String {
    if error.contains("BOT_RESPONSE_TIMEOUT") {
        tr("Бот не ответил", "The bot did not answer").into()
    } else if error.contains("DATA_INVALID") || error.contains("MESSAGE_ID_INVALID") {
        tr("Эта кнопка уже не работает", "This button no longer works").into()
    } else if error.contains("FLOOD_WAIT") {
        tr("Telegram просит подождать: слишком много запросов", "Telegram asks to wait: too many requests").into()
    } else {
        error.to_string()
    }
}

fn found(refs: &Refs, chat: i64) -> anyhow::Result<PeerRef> {
    refs.lock().ok().and_then(|r| r.get(&chat).copied()).context(tr("чат не найден", "chat not found"))
}

pub(super) async fn run(client: Client, tx: Tx, refs: Refs, request: Request) {
    let reply = match request {
        Request::App(launch) => {
            let page = miniapp::page(&client, &refs, &launch).await.map_err(|e| explain(&e.to_string()));
            Reply::App { launch, page }
        }
        Request::AppData { bot, button, data } => {
            if let Err(e) = miniapp::send_data(&client, &refs, bot, button, data).await {
                let _ = tx.send(Event::Error(explain(&e.to_string()))).await;
            }
            return;
        }
        Request::AppInvoke { bot, req, method, params } => {
            // Отказ уходит странице как есть: она различает коды Telegram.
            let result = miniapp::invoke(&client, &refs, bot, method, params).await.map_err(|e| e.to_string());
            Reply::AppInvoked { bot, req, result }
        }
        Request::AppKeep { chat, bot, query_id } => {
            // Не продлилось — окно всё равно остаётся, приложение само покажет отказ.
            let _ = miniapp::keep_alive(&client, &refs, chat, bot, query_id).await;
            return;
        }
        Request::Callback { chat, id, data } => {
            let result = press(&client, &refs, chat, id, data.clone()).await.map_err(|e| explain(&e.to_string()));
            Reply::Answer { chat, id, data, result }
        }
        Request::Info { chat } => Reply::Info { chat, info: info(&client, &refs, chat).await.map_err(|e| e.to_string()) },
        Request::Resolve { username, start } => {
            let chat = resolve(&client, &refs, &username).await.unwrap_or(None);
            Reply::Resolved { username, chat, start }
        }
        Request::Start { chat, param } => {
            if let Err(e) = start(&client, &refs, chat, param).await {
                let _ = tx.send(Event::Error(explain(&e.to_string()))).await;
            }
            return;
        }
    };
    let _ = tx.send(Event::Bot(reply)).await;
}

async fn press(client: &Client, refs: &Refs, chat: i64, id: i32, data: Vec<u8>) -> anyhow::Result<Answer> {
    let peer = found(refs, chat)?;
    let (peer, id) = super::migrated::route(client, chat, peer, id).await?;
    let tl::enums::messages::BotCallbackAnswer::Answer(a) = client
        .invoke(&tl::functions::messages::GetBotCallbackAnswer {
            game: false,
            peer: peer.into(),
            msg_id: id,
            data: Some(data),
            password: None,
        })
        .await?;
    Ok(Answer { alert: a.alert, message: a.message.unwrap_or_default(), url: a.url.unwrap_or_default() })
}

/// Команды всех ботов чата. `names` — имена ботов, если их надо дописывать к командам.
fn commands(infos: Vec<tl::enums::BotInfo>, names: &std::collections::HashMap<i64, String>) -> Vec<Command> {
    let mut out = Vec::new();
    for info in infos {
        let tl::enums::BotInfo::Info(info) = info;
        let bot = info.user_id.and_then(|id| names.get(&id)).cloned().unwrap_or_default();
        for c in info.commands.unwrap_or_default() {
            let tl::enums::BotCommand::Command(c) = c;
            out.push(Command { name: c.command, description: c.description, bot: bot.clone() });
        }
    }
    out
}

fn usernames(users: Vec<tl::enums::User>) -> std::collections::HashMap<i64, String> {
    users
        .into_iter()
        .filter_map(|u| match u {
            tl::enums::User::User(u) if u.bot => Some((u.id, u.username.unwrap_or_default())),
            _ => None,
        })
        .collect()
}

async fn info(client: &Client, refs: &Refs, chat: i64) -> anyhow::Result<BotChat> {
    let peer = found(refs, chat)?;
    Ok(match peer.id.kind() {
        PeerKind::User => {
            let tl::enums::users::UserFull::Full(f) = client.invoke(&tl::functions::users::GetFullUser { id: peer.into() }).await?;
            let tl::enums::UserFull::Full(u) = f.full_user;
            let Some(tl::enums::BotInfo::Info(mut bot)) = u.bot_info else { return Ok(BotChat::default()) };
            let about = bot.description.take().unwrap_or_default();
            bot.user_id = None;
            let menu = match bot.menu_button.take() {
                Some(tl::enums::BotMenuButton::Button(m)) if crate::bots::web_link(&m.url) => Some((m.text, m.url)),
                _ => None,
            };
            BotChat { commands: commands(vec![bot.into()], &Default::default()), menu, about }
        }
        PeerKind::Channel => {
            let tl::enums::messages::ChatFull::Full(f) =
                client.invoke(&tl::functions::channels::GetFullChannel { channel: peer.into() }).await?;
            let infos = match f.full_chat {
                tl::enums::ChatFull::ChannelFull(c) => c.bot_info,
                _ => Vec::new(),
            };
            BotChat { commands: commands(infos, &usernames(f.users)), ..Default::default() }
        }
        PeerKind::Chat => {
            let chat_id = peer.id.bare_id().context(tr("чат не найден", "chat not found"))?;
            let tl::enums::messages::ChatFull::Full(f) = client.invoke(&tl::functions::messages::GetFullChat { chat_id }).await?;
            let infos = match f.full_chat {
                tl::enums::ChatFull::Full(c) => c.bot_info.unwrap_or_default(),
                _ => Vec::new(),
            };
            BotChat { commands: commands(infos, &usernames(f.users)), ..Default::default() }
        }
    })
}

async fn resolve(client: &Client, refs: &Refs, username: &str) -> anyhow::Result<Option<Chat>> {
    let Some(peer) = client.resolve_username(username).await? else { return Ok(None) };
    let grammers_client::peer::Peer::User(user) = &peer else { return Ok(None) };
    if !user.is_bot() {
        return Ok(None);
    }
    let Some(found) = peer.to_ref().await.ok().flatten() else { return Ok(None) };
    let id = found.id.bot_api_dialog_id_unchecked();
    if let Ok(mut r) = refs.lock() {
        r.entry(id).or_insert(found);
    }
    Ok(Some(blank_chat(id, super::name_of(&peer), username)))
}

/// Бот, с которым переписки ещё нет.
fn blank_chat(id: i64, name: String, username: &str) -> Chat {
    Chat {
        id,
        name,
        last_text: String::new(),
        last_date: 0,
        unread: 0,
        kind: ChatKind::Bot,
        last_out: false, read_outbox: 0,
        username: username.to_string(),
        pinned: false,
        muted: false,
        archived: false,
        unread_mark: false,
        forum: false,
        top: 0,
    }
}

/// «Start» по ссылке с параметром. Отправленное «/start» придёт обычным обновлением.
async fn start(client: &Client, refs: &Refs, chat: i64, param: String) -> anyhow::Result<()> {
    let peer = found(refs, chat)?;
    let random_id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as i64);
    client
        .invoke(&tl::functions::messages::StartBot { bot: peer.into(), peer: peer.into(), random_id, start_param: param })
        .await?;
    Ok(())
}

// ---- демо ----

const DEMO_BOT: i64 = 6;
const DEMO_NEW_BOT: i64 = 7;
/// В демо окно всё равно показывает вшитую страницу.
const DEMO_APP: &str = "https://ciel.localhost/demo";

pub(super) fn demo_chats() -> Vec<Chat> {
    let mut bot = blank_chat(DEMO_BOT, "Демо-бот".into(), "ciel_demo_bot");
    bot.last_date = 1_790_000_100;
    bot.last_text = "Выберите пункт".into();
    let mut new = blank_chat(DEMO_NEW_BOT, "Новый бот".into(), "ciel_new_bot");
    new.last_date = 1_790_000_050;
    vec![bot, new]
}

fn button(text: &str, action: Action) -> Button {
    Button { text: text.into(), action, tint: None }
}

fn demo_msg(chat: i64, id: i32, outgoing: bool, text: &str, markup: Option<Markup>) -> Msg {
    let spans = text
        .match_indices('/')
        .map(|(at, _)| at..at + 1 + text[at + 1..].find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(text.len() - at - 1))
        .filter(|range| range.len() > 1)
        .map(|range| Span { range, kind: SpanKind::BotCommand })
        .collect();
    Msg { chat_id: chat, outgoing, text: text.into(), spans, date: 1_790_000_000 + id as i64, markup: markup.map(Box::new), ..Msg::blank(id) }
}

fn demo_history() -> Vec<Msg> {
    let inline = Markup::Inline(vec![
        vec![button("Тост", Action::Callback(b"toast".to_vec())), button("Окно", Action::Callback(b"alert".to_vec()))],
        vec![button("Изменить сообщение", Action::Callback(b"edit".to_vec())), button("Молчит", Action::Callback(b"silent".to_vec()))],
        vec![button("Открыть сайт", Action::Url("https://example.com/page".into())), button("Копировать код", Action::Copy("CIEL-2026".into()))],
        vec![
            Button { tint: Some(Tint::Success), ..button("Оплатить", Action::Unsupported(Why::Payment)) },
            Button { tint: Some(Tint::Primary), ..button("Приложение", Action::WebApp(DEMO_APP.into())) },
            Button { tint: Some(Tint::Danger), ..button("Выключена", Action::Disabled) },
        ],
    ]);
    let keys = Markup::Keyboard(Keyboard {
        rows: vec![
            vec![button("Привет", Action::Send), button("Помощь", Action::Send)],
            vec![button("Мой номер", Action::Unsupported(Why::Phone)), button("Где я", Action::Unsupported(Why::Location))],
            vec![button("Заказ", Action::WebApp(DEMO_APP.into()))],
        ],
        single_use: false,
        placeholder: "Выберите пункт".into(),
    });
    vec![
        demo_msg(DEMO_BOT, 1, true, "/start", None),
        demo_msg(DEMO_BOT, 2, false, "Привет! Это демо-бот. Команды: /help и /settings.", Some(keys)),
        demo_msg(DEMO_BOT, 3, false, "Выберите пункт", Some(inline)),
    ]
}

fn demo_info() -> BotChat {
    let command = |name: &str, description: &str| Command { name: name.into(), description: description.into(), bot: String::new() };
    BotChat {
        commands: vec![command("start", "Начать заново"), command("help", "Что умеет бот"), command("settings", "Настройки")],
        about: "Я показываю, как выглядят боты в cielgram.".into(),
        menu: Some(("Меню".into(), DEMO_APP.into())),
    }
}

/// Отвечает за демо-ботов. `false` — команда не про них.
pub(super) async fn demo(cmd: &Cmd, tx: &async_channel::Sender<Event>, next: &mut i32) -> bool {
    let send = |e: Event| async move {
        let _ = tx.send(e).await;
    };
    match cmd {
        Cmd::OpenChat(chat @ (DEMO_BOT | DEMO_NEW_BOT)) => {
            let msgs = if *chat == DEMO_BOT { demo_history() } else { Vec::new() };
            send(Event::History { chat: *chat, msgs, older: false }).await;
        }
        // Старше показанного у демо-ботов ничего нет.
        Cmd::LoadOlder { chat: chat @ (DEMO_BOT | DEMO_NEW_BOT), .. } => send(Event::History { chat: *chat, msgs: Vec::new(), older: true }).await,
        Cmd::Send { chat: chat @ (DEMO_BOT | DEMO_NEW_BOT), text, reply_to, .. } => {
            *next += 2;
            let mut mine = demo_msg(*chat, 100 + *next, true, text, None);
            mine.reply_to = *reply_to;
            send(Event::New(mine)).await;
            let answer = if text == "/settings" {
                demo_msg(*chat, 101 + *next, false, "Напишите своё имя ответом", Some(Markup::ForceReply))
            } else if text == "/help" {
                demo_msg(*chat, 101 + *next, false, "Клавиатуру убрал.", Some(Markup::Hide))
            } else {
                demo_msg(*chat, 101 + *next, false, &format!("Вы написали: {text}"), None)
            };
            send(Event::New(answer)).await;
        }
        Cmd::Bot(Request::Info { chat }) => send(Event::Bot(Reply::Info { chat: *chat, info: Ok(demo_info()) })).await,
        Cmd::Bot(Request::Callback { chat, id, data }) => {
            tokio::time::sleep(std::time::Duration::from_millis(700)).await;
            let result = match data.as_slice() {
                b"toast" => Ok(Answer { message: "Бот принял нажатие".into(), ..Default::default() }),
                b"alert" => Ok(Answer { alert: true, message: "Это окно показал бот.".into(), ..Default::default() }),
                b"silent" => Err(explain("BOT_RESPONSE_TIMEOUT")),
                _ => {
                    let mut msg = demo_history().remove(2);
                    msg.text = "Сообщение изменено ботом".into();
                    msg.markup = Some(Box::new(Markup::Inline(vec![vec![button("Ещё раз", Action::Callback(b"toast".to_vec()))]])));
                    send(Event::Edited(msg)).await;
                    Ok(Answer::default())
                }
            };
            send(Event::Bot(Reply::Answer { chat: *chat, id: *id, data: data.clone(), result })).await;
        }
        Cmd::Bot(Request::App(launch)) => {
            let page = Ok(crate::miniapp::Page { bot: DEMO_BOT, title: "Демо-бот".into(), url: DEMO_APP.into(), query_id: None });
            send(Event::Bot(Reply::App { launch: launch.clone(), page })).await;
        }
        Cmd::Bot(Request::AppInvoke { bot, req, .. }) => {
            send(Event::Bot(Reply::AppInvoked { bot: *bot, req: req.clone(), result: Ok("[\"ciel\"]".into()) })).await;
        }
        Cmd::Bot(Request::AppData { data, .. }) => {
            *next += 2;
            send(Event::New(demo_msg(DEMO_BOT, 101 + *next, false, &format!("Бот получил данные: {data}"), None))).await;
        }
        Cmd::Bot(Request::Resolve { username, start }) => {
            let chat = demo_chats().into_iter().find(|c| c.username.eq_ignore_ascii_case(username));
            send(Event::Bot(Reply::Resolved { username: username.clone(), chat, start: start.clone() })).await;
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(selective: bool) -> tl::enums::ReplyMarkup {
        let button = |t: tl::enums::ButtonType| tl::types::KeyboardButton { style: None, text: "x".into(), r#type: t }.into();
        tl::types::ReplyKeyboardMarkup {
            resize: true,
            single_use: true,
            selective,
            persistent: false,
            force_reply: false,
            rows: vec![tl::types::KeyboardButtonRow {
                buttons: vec![button(tl::enums::ButtonType::Default), button(tl::enums::ButtonType::RequestPhone), button(tl::enums::ButtonType::RequestGeoLocation)],
            }
            .into()],
            placeholder: None,
        }
        .into()
    }

    #[test]
    fn phone_and_location_requests_are_never_plain_buttons() {
        let Some(Markup::Keyboard(k)) = convert(keys(false), false) else { panic!("клавиатура") };
        let actions: Vec<&Action> = k.rows[0].iter().map(|b| &b.action).collect();
        assert_eq!(actions, [&Action::Send, &Action::Unsupported(Why::Phone), &Action::Unsupported(Why::Location)]);
        assert!(k.single_use);
    }

    #[test]
    fn a_selective_keyboard_is_only_for_the_one_it_names() {
        assert_eq!(convert(keys(true), false), None);
        assert!(convert(keys(true), true).is_some());
    }

    #[test]
    fn inline_buttons_keep_their_meaning() {
        use tl::enums::InlineButtonType as T;
        let b = |t: T| inline_button(tl::types::KeyboardInlineButton { style: None, text: "x".into(), r#type: t }.into()).action;
        assert_eq!(b(T::Url(tl::types::InlineButtonTypeUrl { url: "file:///c:/a".into() })), Action::Unsupported(Why::Link));
        assert_eq!(b(T::Callback(tl::types::InlineButtonTypeCallback { requires_password: true, data: vec![1] })), Action::Unsupported(Why::Password));
        assert_eq!(b(T::Callback(tl::types::InlineButtonTypeCallback { requires_password: false, data: vec![1] })), Action::Callback(vec![1]));
        assert_eq!(b(T::Buy), Action::Unsupported(Why::Payment));
    }
}
