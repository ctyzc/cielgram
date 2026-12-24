//! Мини-приложения ботов: протокол страницы и состояние окна.
//! Только данные и правила — ни Win32, ни grammers здесь нет.

mod window;

use serde_json::{Value, json};

pub use window::{Handle, Spec, open};

/// Откуда открывают приложение: от этого зависит запрос к Telegram.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// Кнопка `web_app` под сообщением.
    Inline { url: String },
    /// Кнопка клавиатуры: только она может отправить данные боту.
    Keyboard { url: String, button: String },
    /// Кнопка меню бота рядом с полем ввода.
    Menu { url: String },
    /// Ссылка `t.me/<бот>/<приложение>`.
    Named { short_name: String, start: Option<String> },
    /// Ссылка `t.me/<бот>?startapp`.
    Main { start: Option<String> },
}

/// Что окно просит открыть.
#[derive(Clone, Debug, PartialEq)]
pub struct Launch {
    /// Бот по имени из ссылки; пусто — бот открытой переписки `chat`.
    pub username: String,
    /// Переписка, откуда открыли (0 — из ссылки без переписки).
    pub chat: i64,
    pub source: Source,
}

/// Ответ Telegram: адрес страницы. В адресе лежат подписанные данные входа, в лог он не идёт.
#[derive(Clone)]
pub struct Page {
    /// Чат бота: по нему идут запросы от приложения.
    pub bot: i64,
    pub title: String,
    pub url: String,
    /// Есть у приложений из кнопки и меню: пока окно открыто, его надо продлевать.
    pub query_id: Option<i64>,
}

impl std::fmt::Debug for Page {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Page(bot {})", self.bot)
    }
}

/// Как окну приложения ходить в интернет.
#[derive(Clone, Debug, PartialEq)]
pub enum Route {
    Direct,
    /// Через SOCKS5 без пароля: `адрес:порт`.
    Socks5(String),
    /// Прокси выбран, но WebView2 им пользоваться не умеет (MTProxy, пароль):
    /// сайт увидит настоящий адрес.
    Exposed,
}

pub fn route(proxy: &str) -> Route {
    if proxy.is_empty() {
        return Route::Direct;
    }
    match proxy.strip_prefix("socks5://") {
        // Адрес уходит в командную строку браузера: ничего, кроме адреса и порта.
        Some(a) if !a.is_empty() && a.chars().all(|c| c.is_ascii_alphanumeric() || ".-_:[]".contains(c)) => Route::Socks5(a.to_string()),
        _ => Route::Exposed,
    }
}

/// Маршрут по прокси, с которым работает Telegram, а пока его нет — по выбранному.
pub fn current_route() -> Route {
    let active = crate::settings::active_proxy();
    route(&if active.is_empty() { crate::settings::proxy() } else { active })
}

/// Имя бота, приложение и параметр из ссылки `t.me/…`. `None` — это не мини-приложение.
pub fn app_link(url: &str) -> Option<(String, Source)> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).unwrap_or(url);
    let rest = rest.strip_prefix("t.me/").or_else(|| rest.strip_prefix("telegram.me/"))?;
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let word = |s: &str| !s.is_empty() && s.len() <= 512 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    let mut parts = path.trim_end_matches('/').split('/');
    let bot = parts.next().filter(|b| word(b) && b.to_ascii_lowercase().ends_with("bot"))?;
    let app = parts.next();
    if parts.next().is_some() {
        return None;
    }
    let mut start = None;
    let mut wanted = false;
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        match key {
            "startapp" => {
                wanted = true;
                start = Some(value).filter(|v| word(v)).map(str::to_string);
            }
            "mode" => {}
            _ => return None,
        }
    }
    let source = match app {
        Some(name) if word(name) && name.parse::<u32>().is_err() => Source::Named { short_name: name.to_string(), start },
        None if wanted => Source::Main { start },
        _ => return None,
    };
    Some((bot.to_string(), source))
}

/// Цвета cielgram в том виде, в каком их ждёт страница.
pub fn theme_params() -> Value {
    use crate::theme as t;
    let hex = |v: u32| format!("#{v:06x}");
    let (button, ink) = t::on_colors();
    json!({
        "bg_color": hex(t::BACKDROP),
        "secondary_bg_color": hex(t::PANEL),
        "section_bg_color": hex(t::PANEL),
        "header_bg_color": hex(t::PANEL),
        "bottom_bar_bg_color": hex(t::PANEL),
        "section_separator_color": hex(t::BORDER),
        "text_color": hex(t::FG),
        "hint_color": hex(t::SUB),
        "subtitle_text_color": hex(t::SUB),
        "section_header_text_color": hex(t::SUB),
        "link_color": hex(t::link(false)),
        "accent_text_color": hex(t::link(false)),
        "destructive_text_color": hex(t::RED),
        "button_color": hex(button),
        "button_text_color": hex(ink),
    })
}

/// Событие в страницу: разные библиотеки слушают разные объекты.
pub fn receive_js(event: &str, data: &Value) -> String {
    let event = Value::from(event);
    format!(
        "(function(e,d){{var t=window.Telegram;if(t&&t.WebView&&t.WebView.receiveEvent){{t.WebView.receiveEvent(e,d)}}else if(window.TelegramGameProxy){{window.TelegramGameProxy.receiveEvent(e,d)}}}})({event},{data})"
    )
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Button {
    pub visible: bool,
    pub active: bool,
    pub progress: bool,
    pub text: String,
    pub color: String,
    pub text_color: String,
}

/// Кто спрашивает во всплывающем окне.
#[derive(Clone, Debug, PartialEq)]
enum Asker {
    /// Сама страница: ей и отвечаем номером кнопки.
    Page,
    /// Открыть ссылку в браузере.
    Link(String),
    /// Закрыть с несохранёнными изменениями.
    Close,
    /// Наше сообщение «не поддерживается».
    Notice,
}

#[derive(Clone, Debug, PartialEq)]
struct Popup {
    asker: Asker,
    title: String,
    message: String,
    /// Номер, подпись, «опасная».
    buttons: Vec<(String, String, bool)>,
}

/// Что окно должно сделать.
#[derive(Debug, PartialEq)]
pub enum Effect {
    /// Событие в страницу.
    Page(&'static str, Value),
    /// Перерисовать шапку и кнопки.
    Redraw,
    Close,
    Out(Out),
}

/// Что окно сообщает программе.
#[derive(Debug, PartialEq)]
pub enum Out {
    /// `web_app_data_send`: данные уйдут боту от имени пользователя.
    SendData(String),
    /// Метод вроде облачного хранилища.
    Invoke { req: String, method: String, params: String },
    OpenLink(String),
    /// Ссылка внутри Telegram: путь после `t.me`.
    OpenTgLink(String),
    KeepAlive,
    Closed,
}

/// Состояние открытого приложения.
pub struct App {
    pub title: String,
    /// Открыто кнопкой клавиатуры.
    keyboard: bool,
    back: bool,
    main: Button,
    secondary: Button,
    confirm_close: bool,
    header: String,
    popup: Option<Popup>,
}

/// Только `#rrggbb`: значение уходит в стили нашей шапки.
fn color(v: &Value) -> Option<String> {
    let s = v.as_str()?;
    (s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())).then(|| s.to_string())
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn set_button(button: &mut Button, data: &Value) {
    let flag = |k: &str, was: bool| data.get(k).and_then(Value::as_bool).unwrap_or(was);
    button.visible = flag("is_visible", button.visible);
    button.active = flag("is_active", true);
    button.progress = flag("is_progress_visible", false);
    if let Some(text) = data.get("text").and_then(Value::as_str) {
        button.text = cut(text, 64);
    }
    if let Some(v) = data.get("color").and_then(color) {
        button.color = v;
    }
    if let Some(v) = data.get("text_color").and_then(color) {
        button.text_color = v;
    }
}

impl App {
    pub fn new(title: String, keyboard: bool) -> App {
        let theme = theme_params();
        let of = |k: &str| theme[k].as_str().unwrap_or_default().to_string();
        let button = Button { color: of("button_color"), text_color: of("button_text_color"), ..Default::default() };
        App {
            title,
            keyboard,
            back: false,
            main: button.clone(),
            secondary: button,
            confirm_close: false,
            header: of("header_bg_color"),
            popup: None,
        }
    }

    /// Высота нижней полосы в точках: 0, пока страница не показала кнопок.
    pub fn bottom_height(&self) -> u32 {
        match (self.main.visible, self.secondary.visible) {
            (false, false) => 0,
            (true, true) => 104,
            _ => 58,
        }
    }

    /// Пока всплывающее окно открыто, страница прячется под ним.
    pub fn popup_open(&self) -> bool {
        self.popup.is_some()
    }

    /// Всё, что рисует наша шапка.
    pub fn view(&self) -> Value {
        let button = |b: &Button| b.visible.then(|| json!({ "text": b.text, "active": b.active, "progress": b.progress, "color": b.color, "ink": b.text_color }));
        json!({
            "title": self.title,
            "back": self.back,
            "header": self.header,
            "main": button(&self.main),
            "secondary": button(&self.secondary),
            "popup": self.popup.as_ref().map(|p| json!({
                "title": p.title,
                "message": p.message,
                "buttons": p.buttons.iter().map(|(id, text, danger)| json!({ "id": id, "text": text, "danger": danger })).collect::<Vec<_>>(),
            })),
            "theme": theme_params(),
        })
    }

    fn notice(&mut self, message: &str) -> Effect {
        self.popup = Some(Popup {
            asker: Asker::Notice,
            title: String::new(),
            message: message.to_string(),
            buttons: vec![("ok".into(), "OK".into(), false)],
        });
        Effect::Redraw
    }

    fn ask_link(&mut self, url: &str) -> Vec<Effect> {
        // Открытый вопрос не подменяется: иначе страница успеет сменить адрес под нажатием.
        if self.popup.is_some() || !crate::bots::web_link(url) || url.len() > 4096 {
            return Vec::new();
        }
        use crate::lang::tr;
        self.popup = Some(Popup {
            asker: Asker::Link(url.to_string()),
            title: tr("Открыть ссылку?", "Open this link?").into(),
            message: url.to_string(),
            buttons: vec![("open".into(), tr("Открыть", "Open").into(), false), ("cancel".into(), tr("Отмена", "Cancel").into(), false)],
        });
        vec![Effect::Redraw]
    }

    /// Крестик окна.
    pub fn close_requested(&mut self) -> Vec<Effect> {
        use crate::lang::tr;
        // Второй раз подряд закрываем без вопросов: страница не должна удерживать окно.
        if !self.confirm_close || self.popup.as_ref().is_some_and(|p| p.asker == Asker::Close) {
            return vec![Effect::Close];
        }
        self.popup = Some(Popup {
            asker: Asker::Close,
            title: tr("Закрыть приложение?", "Close the app?").into(),
            message: tr("Несохранённые изменения могут пропасть.", "Changes you made may not be saved.").into(),
            buttons: vec![("close".into(), tr("Закрыть", "Close").into(), true), ("cancel".into(), tr("Отмена", "Cancel").into(), false)],
        });
        vec![Effect::Redraw]
    }

    /// Событие от страницы: тип и данные, как их передал `postEvent`.
    pub fn on_page(&mut self, event: &str, data: &str) -> Vec<Effect> {
        use crate::lang::tr;
        let data: Value = serde_json::from_str(data).unwrap_or(Value::Null);
        let text = |k: &str| data.get(k).and_then(Value::as_str).unwrap_or_default();
        let req = || text("req_id").to_string();
        match event {
            "web_app_request_theme" => vec![Effect::Page("theme_changed", json!({ "theme_params": theme_params() }))],
            "web_app_request_safe_area" => vec![Effect::Page("safe_area_changed", json!({ "top": 0, "bottom": 0, "left": 0, "right": 0 }))],
            "web_app_request_content_safe_area" => vec![Effect::Page("content_safe_area_changed", json!({ "top": 0, "bottom": 0, "left": 0, "right": 0 }))],
            "web_app_close" => vec![Effect::Close],
            "web_app_setup_main_button" => {
                set_button(&mut self.main, &data);
                vec![Effect::Redraw]
            }
            "web_app_setup_secondary_button" => {
                set_button(&mut self.secondary, &data);
                vec![Effect::Redraw]
            }
            "web_app_setup_back_button" => {
                self.back = data.get("is_visible").and_then(Value::as_bool).unwrap_or(false);
                vec![Effect::Redraw]
            }
            "web_app_setup_closing_behavior" => {
                self.confirm_close = data.get("need_confirmation").and_then(Value::as_bool).unwrap_or(false);
                Vec::new()
            }
            "web_app_set_header_color" => {
                let theme = theme_params();
                let found = data.get("color").and_then(color).or_else(|| theme[text("color_key")].as_str().map(str::to_string));
                match found {
                    Some(v) => {
                        self.header = v;
                        vec![Effect::Redraw]
                    }
                    None => Vec::new(),
                }
            }
            "web_app_open_popup" => {
                // Чужое окно не должно заменять наше подтверждение.
                if self.popup.is_some() {
                    return Vec::new();
                }
                let buttons = data.get("buttons").and_then(Value::as_array).into_iter().flatten().take(3).map(|b| {
                    let get = |k: &str| b.get(k).and_then(Value::as_str).unwrap_or_default();
                    let label = match get("type") {
                        "ok" => "OK".to_string(),
                        "close" => tr("Закрыть", "Close").to_string(),
                        "cancel" => tr("Отмена", "Cancel").to_string(),
                        _ => cut(get("text"), 64),
                    };
                    (cut(get("id"), 64), label, get("type") == "destructive")
                });
                let mut buttons: Vec<_> = buttons.collect();
                if buttons.is_empty() {
                    buttons.push((String::new(), "OK".into(), false));
                }
                self.popup = Some(Popup { asker: Asker::Page, title: cut(text("title"), 64), message: cut(text("message"), 256), buttons });
                vec![Effect::Redraw]
            }
            "web_app_open_link" => self.ask_link(text("url")),
            "web_app_open_tg_link" => match text("path_full") {
                p if p.starts_with('/') && p.len() < 2048 => vec![Effect::Out(Out::OpenTgLink(p.to_string()))],
                _ => Vec::new(),
            },
            "web_app_data_send" => {
                let payload = text("data");
                if !self.keyboard || payload.is_empty() || payload.len() > 4096 {
                    return Vec::new();
                }
                vec![Effect::Out(Out::SendData(payload.to_string())), Effect::Close]
            }
            "web_app_invoke_custom_method" => {
                let (req, method) = (req(), text("method").to_string());
                // Контакт отдаётся только после отправки номера, а мы его не отправляем.
                if method == "getRequestedContact" {
                    return vec![Effect::Page("custom_method_invoked", json!({ "req_id": req, "error": "UNSUPPORTED" }))];
                }
                let params = data.get("params").cloned().unwrap_or_else(|| json!({})).to_string();
                if method.is_empty() || method.len() > 64 || params.len() > 16 * 1024 {
                    return vec![Effect::Page("custom_method_invoked", json!({ "req_id": req, "error": "BAD_REQUEST" }))];
                }
                vec![Effect::Out(Out::Invoke { req, method, params })]
            }
            "web_app_request_phone" => vec![
                Effect::Page("phone_requested", json!({ "status": "cancelled" })),
                self.notice(tr("Приложение просит номер телефона. cielgram не передаёт его.", "The app asks for your phone number. cielgram does not share it.")),
            ],
            "web_app_request_location" => vec![
                Effect::Page("location_requested", json!({ "available": false })),
                self.notice(tr("Приложение просит геопозицию. cielgram не передаёт её.", "The app asks for your location. cielgram does not share it.")),
            ],
            "web_app_check_location" => vec![Effect::Page("location_checked", json!({ "available": false }))],
            "web_app_request_write_access" => vec![Effect::Page("write_access_requested", json!({ "status": "cancelled" }))],
            "web_app_open_invoice" => vec![
                Effect::Page("invoice_closed", json!({ "slug": text("slug"), "status": "cancelled" })),
                self.notice(tr("Оплата в cielgram не поддерживается.", "Payments are not supported in cielgram.")),
            ],
            // Буфер обмена странице не отдаём: в ответе нет поля `data`.
            "web_app_read_text_from_clipboard" => vec![Effect::Page("clipboard_text_received", json!({ "req_id": req() }))],
            "web_app_biometry_get_info" => vec![Effect::Page("biometry_info_received", json!({ "available": false }))],
            _ => Vec::new(),
        }
    }

    /// Нажатие в нашей шапке.
    pub fn on_chrome(&mut self, action: &str, id: &str) -> Vec<Effect> {
        match action {
            "back" if self.back => vec![Effect::Page("back_button_pressed", Value::Null)],
            "main" if self.main.visible && self.main.active => vec![Effect::Page("main_button_pressed", Value::Null)],
            "secondary" if self.secondary.visible && self.secondary.active => vec![Effect::Page("secondary_button_pressed", Value::Null)],
            "popup" => {
                let Some(popup) = self.popup.take() else { return Vec::new() };
                let chosen = popup.buttons.iter().any(|b| b.0 == id).then_some(id);
                let mut out = vec![Effect::Redraw];
                match popup.asker {
                    Asker::Page => out.push(Effect::Page("popup_closed", chosen.map_or_else(|| json!({}), |id| json!({ "button_id": id })))),
                    Asker::Link(url) if chosen == Some("open") => out.push(Effect::Out(Out::OpenLink(url))),
                    Asker::Close if chosen == Some("close") => out.push(Effect::Close),
                    _ => {}
                }
                out
            }
            _ => Vec::new(),
        }
    }
}

/// Что программа передаёт в открытое окно.
#[derive(Debug)]
pub enum Back {
    /// Ответ на `Out::Invoke`.
    Invoked { req: String, result: Result<String, String> },
}

pub fn invoked(req: String, result: Result<String, String>) -> Value {
    match result {
        Ok(json) => json!({ "req_id": req, "result": serde_json::from_str::<Value>(&json).unwrap_or(Value::Null) }),
        Err(error) => json!({ "req_id": req, "error": error }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(keyboard: bool) -> App {
        App::new("Бот".into(), keyboard)
    }

    #[test]
    fn only_a_socks5_proxy_without_password_reaches_the_window() {
        assert_eq!(route(""), Route::Direct);
        assert_eq!(route("socks5://127.0.0.1:1080"), Route::Socks5("127.0.0.1:1080".into()));
        assert_eq!(route("socks5://[::1]:1080"), Route::Socks5("[::1]:1080".into()));
        for p in ["socks5://bob:pw@host:1", "socks5://host:1 --no-sandbox", "tg://proxy?server=a&port=1&secret=00"] {
            assert_eq!(route(p), Route::Exposed, "{p}");
        }
    }

    #[test]
    fn a_page_cannot_swap_the_address_under_the_question() {
        let mut a = app(false);
        a.on_page("web_app_open_link", r#"{"url":"https://first.example/"}"#);
        assert!(a.on_page("web_app_open_link", r#"{"url":"https://second.example/"}"#).is_empty());
        let out = a.on_chrome("popup", "open");
        assert!(out.contains(&Effect::Out(Out::OpenLink("https://first.example/".into()))));
    }

    #[test]
    fn app_links_are_told_apart_from_other_links() {
        let named = |s: &str, start: Option<&str>| Source::Named { short_name: s.into(), start: start.map(Into::into) };
        assert_eq!(app_link("https://t.me/ciel_bot/game"), Some(("ciel_bot".into(), named("game", None))));
        assert_eq!(app_link("t.me/ciel_bot/game?startapp=a-1&mode=compact"), Some(("ciel_bot".into(), named("game", Some("a-1")))));
        assert_eq!(app_link("https://t.me/ciel_bot?startapp"), Some(("ciel_bot".into(), Source::Main { start: None })));
        for other in [
            "https://t.me/ciel_bot",
            "https://t.me/ciel_bot?start=1",
            "https://t.me/durov/12",
            "https://t.me/ciel_bot/12",
            "https://t.me/ciel_bot/a/b",
            "https://evil.example/t.me/ciel_bot/game",
        ] {
            assert_eq!(app_link(other), None, "{other}");
        }
    }

    #[test]
    fn the_page_controls_the_buttons() {
        let mut a = app(false);
        assert_eq!(a.bottom_height(), 0);
        assert!(a.on_chrome("main", "").is_empty(), "кнопки нет");
        a.on_page("web_app_setup_main_button", r##"{"is_visible":true,"text":"Купить","color":"red;}","text_color":"#ffffff"}"##);
        assert_eq!(a.bottom_height(), 58);
        assert_eq!(a.view()["main"]["text"], "Купить");
        assert_ne!(a.view()["main"]["color"], "red;}");
        assert_eq!(a.on_chrome("main", ""), vec![Effect::Page("main_button_pressed", Value::Null)]);
        a.on_page("web_app_setup_main_button", r#"{"is_visible":true,"is_active":false}"#);
        assert!(a.on_chrome("main", "").is_empty());
    }

    #[test]
    fn data_is_sent_only_from_a_keyboard_button() {
        assert!(app(false).on_page("web_app_data_send", r#"{"data":"x"}"#).is_empty());
        assert_eq!(app(true).on_page("web_app_data_send", r#"{"data":"x"}"#), vec![Effect::Out(Out::SendData("x".into())), Effect::Close]);
    }

    #[test]
    fn phone_location_and_clipboard_are_never_shared() {
        let reply = |event: &str| match app(true).on_page(event, r#"{"req_id":"1"}"#).remove(0) {
            Effect::Page(_, v) => v,
            other => panic!("{other:?}"),
        };
        assert_eq!(reply("web_app_request_phone")["status"], "cancelled");
        assert_eq!(reply("web_app_request_location")["available"], false);
        assert_eq!(reply("web_app_read_text_from_clipboard").get("data"), None);
        let contact = app(true).on_page("web_app_invoke_custom_method", r#"{"req_id":"2","method":"getRequestedContact"}"#);
        assert!(matches!(&contact[..], [Effect::Page("custom_method_invoked", v)] if v["error"] == "UNSUPPORTED"));
    }

    #[test]
    fn a_link_opens_only_after_a_yes_and_only_a_web_one() {
        let mut a = app(false);
        assert!(a.on_page("web_app_open_link", r#"{"url":"file:///c:/x.exe"}"#).is_empty());
        a.on_page("web_app_open_link", r#"{"url":"https://example.com/"}"#);
        // Страница не может подменить вопрос своим окном.
        assert!(a.on_page("web_app_open_popup", r#"{"message":"нажми OK","buttons":[{"id":"open","type":"ok"}]}"#).is_empty());
        assert_eq!(a.on_chrome("popup", "open"), vec![Effect::Redraw, Effect::Out(Out::OpenLink("https://example.com/".into()))]);
        assert!(a.on_chrome("popup", "open").is_empty());
    }

    #[test]
    fn closing_asks_once_when_the_page_wants_it() {
        let mut a = app(false);
        assert_eq!(a.close_requested(), vec![Effect::Close]);
        a.on_page("web_app_setup_closing_behavior", r#"{"need_confirmation":true}"#);
        assert_eq!(a.close_requested(), vec![Effect::Redraw]);
        assert_eq!(a.close_requested(), vec![Effect::Close]);
    }
}
