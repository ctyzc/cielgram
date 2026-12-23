//! Боты: кнопки под сообщением, клавиатура под полем ввода, список команд.
//! Только данные и правила — ни grammers, ни GPUI здесь нет.

use serde::{Deserialize, Serialize};

use crate::model::Msg;

/// Разметка, которую бот приложил к сообщению.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Markup {
    /// Кнопки под самим сообщением.
    Inline(Vec<Vec<Button>>),
    /// Клавиатура под полем ввода.
    Keyboard(Keyboard),
    /// Убрать клавиатуру.
    Hide,
    /// Бот просит ответить на это сообщение.
    ForceReply,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Keyboard {
    pub rows: Vec<Vec<Button>>,
    /// После нажатия прячется.
    pub single_use: bool,
    /// Подсказка в поле ввода.
    pub placeholder: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Button {
    pub text: String,
    pub action: Action,
    pub tint: Option<Tint>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Tint {
    Primary,
    Danger,
    Success,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Action {
    /// Кнопка клавиатуры: отправляет свою подпись сообщением.
    Send,
    Callback(Vec<u8>),
    Url(String),
    Copy(String),
    /// Открыть мини-приложение.
    WebApp(String),
    /// Открыть переписку с человеком по его номеру.
    Profile(i64),
    /// Выключена самим ботом.
    Disabled,
    Unsupported(Why),
}

/// Что именно cielgram пока не умеет.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Why {
    Phone,
    Location,
    Poll,
    Peer,
    Payment,
    Game,
    Password,
    SwitchInline,
    Link,
    Other,
}

/// Открываем только обычные веб-ссылки: `file:`, `tg:` и прочие схемы от бота не принимаем.
pub fn web_link(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

pub fn url_action(url: String) -> Action {
    if web_link(&url) { Action::Url(url) } else { Action::Unsupported(Why::Link) }
}

/// Клавиатура, действующая сейчас: от самого нового сообщения, которое о ней говорит.
pub fn keyboard(msgs: &[Msg]) -> Option<(i32, &Keyboard)> {
    for m in msgs.iter().rev().filter(|m| !m.deleted) {
        match m.markup.as_deref() {
            Some(Markup::Keyboard(k)) => return Some((m.id, k)),
            Some(Markup::Hide) => return None,
            _ => {}
        }
    }
    None
}

/// Пора показывать «Start»: в переписке с ботом ещё нет ничего, кроме служебных строк.
pub fn needs_start(msgs: &[Msg]) -> bool {
    msgs.iter().all(|m| m.service.is_some())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    /// Без `/`.
    pub name: String,
    pub description: String,
    /// Имя бота, если его надо дописать к команде (в группах).
    pub bot: String,
}

impl Command {
    pub fn line(&self) -> String {
        if self.bot.is_empty() { format!("/{}", self.name) } else { format!("/{}@{}", self.name, self.bot) }
    }
}

/// Что известно о ботах открытого чата.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BotChat {
    pub commands: Vec<Command>,
    /// Кнопка меню с мини-приложением: подпись и адрес.
    pub menu: Option<(String, String)>,
    /// «Что умеет этот бот?» — только в личной переписке.
    pub about: String,
}

/// Команды, подходящие под набранное. Пока в поле не начало команды — `None`.
pub fn matching<'a>(commands: &'a [Command], typed: &str) -> Option<Vec<&'a Command>> {
    let prefix = typed.strip_prefix('/')?;
    if prefix.chars().any(char::is_whitespace) {
        return None;
    }
    let prefix = prefix.to_lowercase();
    let found: Vec<&Command> = commands.iter().filter(|c| c.line()[1..].to_lowercase().starts_with(&prefix)).collect();
    (!found.is_empty()).then_some(found)
}

/// Имя и параметр из ссылки `t.me/<бот>?start=<параметр>`; годится и просто `t.me/<имя>`.
pub fn bot_link(url: &str) -> Option<(String, Option<String>)> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).unwrap_or(url);
    let rest = rest.strip_prefix("t.me/").or_else(|| rest.strip_prefix("telegram.me/"))?;
    let (name, query) = rest.split_once('?').map_or((rest, ""), |(n, q)| (n, q));
    let name = name.trim_end_matches('/');
    let word = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    // Только боты: их имена кончаются на «bot».
    if !word(name) || !name.to_ascii_lowercase().ends_with("bot") {
        return None;
    }
    let start = match query {
        "" => None,
        q => Some(q.strip_prefix("start=").filter(|p| word(p) && p.len() <= 64)?.to_string()),
    };
    Some((name.to_string(), start))
}

/// Что окно просит у Telegram-части.
#[derive(Debug)]
pub enum Request {
    Callback { chat: i64, id: i32, data: Vec<u8> },
    Info { chat: i64 },
    /// Найти бота по имени.
    Resolve { username: String, start: Option<String> },
    Start { chat: i64, param: String },
    /// Получить адрес мини-приложения.
    App(crate::miniapp::Launch),
    AppData { bot: i64, button: String, data: String },
    AppInvoke { bot: i64, req: String, method: String, params: String },
    AppKeep { chat: i64, bot: i64, query_id: i64 },
}

/// Ответ бота на нажатие кнопки.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub alert: bool,
    pub message: String,
    pub url: String,
}

#[derive(Debug)]
pub enum Reply {
    Answer { chat: i64, id: i32, data: Vec<u8>, result: Result<Answer, String> },
    Info { chat: i64, info: Result<BotChat, String> },
    App { launch: crate::miniapp::Launch, page: Result<crate::miniapp::Page, String> },
    AppInvoked { bot: i64, req: String, result: Result<String, String> },
    /// Бот найден; `None` — это не бот или такого имени нет.
    Resolved { username: String, chat: Option<crate::model::Chat>, start: Option<String> },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: i32, markup: Option<Markup>) -> Msg {
        Msg { markup: markup.map(Box::new), ..Msg::blank(id) }
    }

    fn board(label: &str) -> Markup {
        let button = Button { text: label.into(), action: Action::Send, tint: None };
        Markup::Keyboard(Keyboard { rows: vec![vec![button]], single_use: false, placeholder: String::new() })
    }

    #[test]
    fn the_newest_message_about_the_keyboard_wins() {
        let mut list = vec![msg(1, Some(board("a"))), msg(2, None), msg(3, Some(Markup::Inline(Vec::new())))];
        assert_eq!(keyboard(&list).map(|k| k.0), Some(1));
        list.push(msg(4, Some(board("b"))));
        assert_eq!(keyboard(&list).map(|k| k.0), Some(4));
        list.push(msg(5, Some(Markup::Hide)));
        assert_eq!(keyboard(&list), None);
        list[4].deleted = true;
        assert_eq!(keyboard(&list).map(|k| k.0), Some(4));
    }

    #[test]
    fn start_is_offered_only_in_an_empty_chat() {
        assert!(needs_start(&[]));
        assert!(needs_start(&[Msg { service: Some("joined".into()), ..Msg::blank(1) }]));
        assert!(!needs_start(&[Msg::blank(1)]));
    }

    #[test]
    fn commands_follow_what_is_typed() {
        let list = [
            Command { name: "help".into(), description: String::new(), bot: String::new() },
            Command { name: "settings".into(), description: String::new(), bot: "ciel_bot".into() },
        ];
        assert_eq!(matching(&list, "/").map(|l| l.len()), Some(2));
        assert_eq!(matching(&list, "/SE").map(|l| l[0].line()), Some("/settings@ciel_bot".into()));
        assert_eq!(matching(&list, "/help me"), None);
        assert_eq!(matching(&list, "help"), None);
        assert_eq!(matching(&list, "/zzz"), None);
    }

    #[test]
    fn only_web_links_are_opened() {
        assert!(web_link("HTTPS://example.com"));
        for url in ["file:///c:/x.exe", "tg://resolve?domain=x", "javascript:alert(1)", "example.com"] {
            assert_eq!(url_action(url.into()), Action::Unsupported(Why::Link), "{url}");
        }
    }

    #[test]
    fn bot_links_are_recognised() {
        assert_eq!(bot_link("https://t.me/ciel_bot"), Some(("ciel_bot".into(), None)));
        assert_eq!(bot_link("t.me/CielBot?start=ref-1"), Some(("CielBot".into(), Some("ref-1".into()))));
        assert_eq!(bot_link("https://t.me/durov"), None);
        assert_eq!(bot_link("https://t.me/ciel_bot?startapp=1"), None);
        assert_eq!(bot_link("https://t.me/ciel_bot/app"), None);
        assert_eq!(bot_link("https://evil.example/t.me/ciel_bot"), None);
    }
}
