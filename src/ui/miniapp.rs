//! Запуск мини-приложения из программы и то, что его окно просит обратно.

use gpui_kit::*;

use super::{Cielgram, bots::Dialog};
use crate::{
    bots::Request,
    lang::tr,
    miniapp::{self, Back, Launch, Out, Page, Route, Source},
    model::Cmd,
};

#[derive(Default)]
pub(super) struct MiniApps {
    /// Боты, которым уже сказали «да» в этом запуске.
    allowed: std::collections::HashSet<String>,
    /// Что сейчас открывается или открыто.
    launch: Option<Launch>,
    page: Option<Page>,
    window: Option<miniapp::Handle>,
    /// Номер окна: сообщения от закрытого не трогают новое.
    run: u64,
}

impl Cielgram {
    fn bot_key_of(&self, launch: &Launch) -> String {
        if launch.username.is_empty() {
            self.chats.iter().find(|c| c.id == launch.chat).map(|c| c.username.to_lowercase()).filter(|u| !u.is_empty()).unwrap_or_else(|| launch.chat.to_string())
        } else {
            launch.username.to_lowercase()
        }
    }

    /// Открыть приложение бота. Первый раз спрашиваем: бот увидит, кто его открыл.
    pub(super) fn mini_launch(&mut self, launch: Launch, cx: &mut Context<Self>) {
        // Если прокси на окно не действует, спрашиваем каждый раз.
        if self.apps.allowed.contains(&self.bot_key_of(&launch)) && miniapp::current_route() != Route::Exposed {
            self.mini_request(launch, cx);
        } else {
            let who = if launch.username.is_empty() {
                self.chats.iter().find(|c| c.id == launch.chat).map(|c| c.name.clone()).unwrap_or_default()
            } else {
                format!("@{}", launch.username)
            };
            self.bots.dialog = Some(Dialog::App(who, launch));
        }
        cx.notify();
    }

    pub(super) fn mini_allow(&mut self, launch: Launch, cx: &mut Context<Self>) {
        let key = self.bot_key_of(&launch);
        self.apps.allowed.insert(key);
        self.mini_request(launch, cx);
    }

    fn mini_request(&mut self, launch: Launch, cx: &mut Context<Self>) {
        // Открыто одно приложение: прежнее закрывается.
        self.apps.window = None;
        self.apps.page = None;
        self.apps.run += 1;
        self.apps.launch = Some(launch.clone());
        let _ = self.tg.cmds.send(Cmd::Bot(Request::App(launch)));
        cx.notify();
    }

    /// Telegram дал адрес: открываем окно.
    pub(super) fn mini_open(&mut self, launch: Launch, page: Result<Page, String>, window: &mut Window, cx: &mut Context<Self>) {
        // Пока ждали, попросили открыть другое.
        if self.apps.launch.as_ref() != Some(&launch) {
            return;
        }
        let page = match page {
            Ok(page) => page,
            Err(e) => return self.toast(e, cx),
        };
        let run = self.apps.run;
        let (tx, rx) = async_channel::unbounded();
        let demo = crate::desktop::demo().then(|| {
            // В демо окно встаёт поверх своего же, на втором мониторе, и фокус не забирает.
            let at = window.bounds().origin;
            let scale = window.scale_factor();
            ((f32::from(at.x) * scale) as i32 + 40, (f32::from(at.y) * scale) as i32 + 40)
        });
        // У каждого аккаунта свои входы на сайтах.
        let data = match crate::accounts::current_dir().or_else(crate::settings::dir) {
            Some(dir) => dir.join("webview"),
            None => std::env::temp_dir().join("cielgram-rs").join("webview"),
        };
        let spec = miniapp::Spec {
            title: page.title.clone(),
            url: page.url.clone(),
            keyboard: matches!(launch.source, Source::Keyboard { .. }),
            data,
            proxy: match miniapp::current_route() {
                Route::Socks5(address) => Some(address),
                _ => None,
            },
            demo,
        };
        match miniapp::open(spec, move |out| {
            let _ = tx.try_send(out);
        }) {
            Ok(handle) => {
                self.apps.window = Some(handle);
                self.apps.page = Some(page);
            }
            Err(e) => return self.toast(e, cx),
        }
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(out) = rx.recv().await {
                let closed = out == Out::Closed;
                let alive = this.update_in(cx, |this, window, cx| {
                    if this.apps.run == run {
                        this.mini_event(out, window, cx);
                    }
                });
                if closed || alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Перед сменой аккаунта: окно принадлежит прежнему.
    pub(super) fn close_mini_app(&mut self) {
        self.apps.window = None;
        self.apps.page = None;
        self.apps.launch = None;
        self.apps.run += 1;
    }

    fn mini_event(&mut self, out: Out, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(page), Some(launch)) = (self.apps.page.clone(), self.apps.launch.clone()) else { return };
        match out {
            Out::SendData(data) => {
                if let Source::Keyboard { button, .. } = launch.source {
                    let _ = self.tg.cmds.send(Cmd::Bot(Request::AppData { bot: page.bot, button, data }));
                }
            }
            Out::Invoke { req, method, params } => {
                let _ = self.tg.cmds.send(Cmd::Bot(Request::AppInvoke { bot: page.bot, req, method, params }));
            }
            Out::KeepAlive => {
                if let Some(query_id) = page.query_id {
                    let _ = self.tg.cmds.send(Cmd::Bot(Request::AppKeep { chat: launch.chat, bot: page.bot, query_id }));
                }
            }
            // Пользователь уже нажал «Открыть» в окне приложения.
            Out::OpenLink(url) => {
                if !self.open_bot_link(&url, window, cx) {
                    crate::desktop::open_url(cx, &url);
                }
            }
            Out::OpenTgLink(path) => {
                let url = format!("https://t.me{path}");
                self.apps.window = None;
                if !self.open_bot_link(&url, window, cx) {
                    self.bots.dialog = Some(Dialog::Link(url));
                }
                window.activate_window();
            }
            Out::Closed => {
                self.apps.window = None;
                self.apps.page = None;
                self.apps.launch = None;
            }
        }
        cx.notify();
    }

    pub(super) fn mini_invoked(&mut self, bot: i64, req: String, result: Result<String, String>) {
        if self.apps.page.as_ref().is_some_and(|p| p.bot == bot) {
            if let Some(window) = &self.apps.window {
                window.send(Back::Invoked { req, result });
            }
        }
    }

    /// Вопрос перед первым запуском приложения бота.
    pub(super) fn mini_question(who: &str) -> (String, String) {
        let mut text = tf!(
                "{who} откроет свою веб-страницу в отдельном окне. Она увидит ваше имя и имя пользователя. Номер телефона и геопозицию cielgram не передаёт.",
                "{who} will open its web page in a separate window. It will see your name and username. cielgram does not share your phone number or location."
        );
        if miniapp::current_route() == Route::Exposed {
            text = format!("{}\n\n{text}", tr(
                "Внимание: прокси cielgram на это окно не действует (MTProxy и прокси с паролем браузеру не передать). Сайт увидит ваш настоящий IP-адрес.",
                "Warning: cielgram's proxy does not apply to this window (MTProxy and password proxies cannot be given to the browser). The site will see your real IP address.",
            ));
        }
        (tr("Запустить мини-приложение?", "Launch the mini app?").into(), text)
    }
}
