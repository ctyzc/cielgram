//! Окно «Подключить прокси?» по ссылке `tg://proxy` или `t.me/proxy` из переписки.

use gpui_kit::{
    AnyElement, Context, FontWeight, IntoElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div,
};

use super::{Cielgram, c, mac, motion};
use crate::{lang::tr, mtproxy::Kind, theme};

impl Cielgram {
    pub(super) fn proxy_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = self.proxy_offer.clone();
        let (server, shown, open) = self.motion.proxy_offer.sample("proxy-offer", now, theme::BOX, window, cx)?;
        let kind = match &server.kind {
            Kind::Tls(domain) => tf!("MTProxy, маскировка под {domain}", "MTProxy, disguised as {domain}"),
            _ => "MTProxy".to_string(),
        };
        let line = |name: &str, value: String| {
            div().flex().justify_between().gap_3().text_sm().child(div().text_color(c(theme::SUB)).child(name.to_string())).child(div().min_w_0().truncate().child(value))
        };
        let sheet = mac::sheet(380.)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(tr("Подключить этот прокси?", "Use this proxy?")))
            .child(line(tr("Сервер", "Server"), server.host.clone()))
            .child(line(tr("Порт", "Port"), server.port.to_string()))
            .child(line(tr("Вид", "Type"), kind))
            .child(div().text_sm().text_color(c(theme::SUB)).child(tr(
                "Владелец прокси видит ваш IP-адрес, но не переписку. Прокси заменит тот, что задан сейчас.",
                "The proxy owner sees your IP address but not your messages. It replaces the current proxy.",
            )))
            .child(mac::primary("proxy-connect", tr("Подключить и перезапустить", "Connect and restart")).on_click(cx.listener(|this, _, window, cx| {
                if this.accept_proxy(window, cx) {
                    crate::RESTART.store(true, std::sync::atomic::Ordering::Relaxed);
                    cx.quit();
                }
            })))
            .child(mac::link("proxy-later", tr("Только сохранить", "Only save")).on_click(cx.listener(|this, _, window, cx| {
                this.accept_proxy(window, cx);
            })))
            .child(mac::link("proxy-cancel", tr("Отмена", "Cancel")).on_click(cx.listener(|this, _, _, cx| {
                this.proxy_offer = None;
                cx.notify();
            })));
        Some(motion::layer(mac::overlay_at(sheet, shown).into_any_element(), open))
    }

    fn accept_proxy(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(server) = self.proxy_offer.take() else { return false };
        let link = server.link();
        self.proxy_input.update(cx, |s, cx| s.set_value(link.clone(), window, cx));
        crate::settings::set_proxy(link);
        crate::settings::save();
        self.proxy_note = Some(tr("Сохранено. Заработает после перезапуска.", "Saved. Takes effect after a restart.").to_string());
        cx.notify();
        true
    }
}
