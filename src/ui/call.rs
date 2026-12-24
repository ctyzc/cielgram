//! Окошко звонка в правом верхнем углу: входящий, ход разговора, микрофон и динамики.
//! Переписку оно не закрывает.

use std::time::Duration;

use gpui_kit::{assets::IconName, *};

use super::{Cielgram, c, mac, motion};
use crate::{
    calls::{Request, Stage, View, audio},
    lang::tr,
    model::{ChatKind, Cmd},
    privacy, settings, theme,
};

const RED: u32 = theme::RED;
const GREEN: u32 = 0x34c759;

fn proxy_warning() -> &'static str {
    tr(
        "Звонок пойдёт мимо прокси: звук через него не проходит. Собеседник ваш IP-адрес не увидит (соединение только через серверы Telegram), а серверы Telegram и ваш провайдер увидят, что вы к ним подключаетесь.",
        "The call will bypass the proxy: audio cannot go through it. The other side will not see your IP address (the call goes only through Telegram servers), but Telegram servers and your provider will see the connection.",
    )
}

/// Идёт ли разговор: звонок в любом состоянии, кроме оконченного.
fn running(view: Option<&View>) -> bool {
    view.is_some_and(|v| !matches!(v.stage, Stage::Ended(_)))
}

#[derive(Default)]
pub(super) struct CallUi {
    view: Option<View>,
    /// Открыт выбор устройств: списки микрофонов и динамиков на этот момент.
    devices: Option<(Vec<String>, Vec<String>)>,
    /// Кому хотели позвонить при включённом прокси: сначала предупреждаем.
    ask: Option<i64>,
    /// Номер звонка, для которого уже тикают часы.
    ticking: u64,
}

impl CallUi {
    /// Звонок идёт или показан на экране.
    pub(super) fn on(&self) -> bool {
        self.view.is_some()
    }
}

impl Cielgram {
    pub(super) fn in_call(&self) -> bool {
        running(self.call.view.as_ref())
    }

    fn call_request(&mut self, r: Request) {
        let _ = self.tg.cmds.send(Cmd::Call(r));
    }

    /// Позвонить человеку: из шапки чата или по прошлому звонку в переписке.
    pub(super) fn start_call(&mut self, user: i64, cx: &mut Context<Self>) {
        // Пока идёт один звонок, второй не начинаем.
        if self.call.view.as_ref().is_none_or(|v| matches!(v.stage, Stage::Ended(_))) {
            if settings::proxied() {
                self.call.ask = Some(user);
            } else {
                self.call_request(Request::Start { user });
            }
        }
        cx.notify();
    }

    /// Кнопка в шапке личного чата с человеком.
    pub(super) fn call_button(&self, id: i64, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let person = self.myself != Some(id) && id != crate::replies::CHAT && self.chats.iter().any(|c| c.id == id && matches!(c.kind, ChatKind::Contact | ChatKind::NonContact));
        person.then(|| {
            mac::icon_button("call-start", IconName::Phone).on_click(cx.listener(move |this, _, _, cx| this.start_call(id, cx)))
        })
    }

    pub(super) fn call_event(&mut self, view: View, cx: &mut Context<Self>) {
        let fresh = self.call.view.as_ref().is_none_or(|v| v.call != view.call);
        if fresh {
            self.call.devices = None;
            self.call.ask = None;
            if view.stage == Stage::Incoming {
                self.announce_call(view.user);
            }
        }
        if view.since.is_some() && self.call.ticking != view.call {
            self.call.ticking = view.call;
            let call = view.call;
            // Раз в секунду перерисовываем длительность, пока этот разговор идёт.
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let going = this
                        .update(cx, |this, cx| {
                            cx.notify();
                            this.call.view.as_ref().is_some_and(|v| v.call == call && !matches!(v.stage, Stage::Ended(_)))
                        })
                        .unwrap_or(false);
                    if !going {
                        break;
                    }
                }
            })
            .detach();
        }
        if matches!(view.stage, Stage::Ended(_)) {
            let call = view.call;
            self.call.devices = None;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(2500)).await;
                let _ = this.update(cx, |this, cx| {
                    if this.call.view.as_ref().is_some_and(|v| v.call == call) {
                        this.call.view = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        self.call.view = Some(view);
        cx.notify();
    }

    /// Входящий должно быть видно и когда окно свёрнуто в трей.
    fn announce_call(&self, user: i64) {
        // Демо не вылезает поверх чужих окон.
        if crate::desktop::demo() {
            return;
        }
        if settings::notify() {
            let (name, body) = privacy::notification(privacy::on(), self.call_name(user), tr("Входящий звонок", "Incoming call").to_string());
            crate::tray::notify(0, &name, &body);
        }
        if crate::tray::hidden() {
            crate::tray::show_main();
        }
        super::flash_if_unfocused();
    }

    fn call_name(&self, user: i64) -> String {
        match self.chats.iter().find(|c| c.id == user) {
            Some(chat) => privacy::chat_name(privacy::on(), chat),
            None => tr("Неизвестный", "Unknown").to_string(),
        }
    }

    /// Вопрос перед звонком, когда выбран прокси.
    fn call_question(&self, user: i64, cx: &mut Context<Self>) -> AnyElement {
        let card = mac::sheet(300.)
            .shadow_lg()
            .occlude()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(self.call_name(user)))
            .child(div().text_sm().text_color(c(theme::SUB)).child(proxy_warning()))
            .child(mac::primary("call-anyway", tr("Всё равно позвонить", "Call anyway")).on_click(cx.listener(move |this, _, _, cx| {
                this.call.ask = None;
                this.call_request(Request::Start { user });
                cx.notify();
            })))
            .child(mac::link("call-not", tr("Отмена", "Cancel")).on_click(cx.listener(|this, _, _, cx| {
                this.call.ask = None;
                cx.notify();
            })));
        div().absolute().top(px(64.)).right(px(12.)).child(card).into_any_element()
    }

    pub(super) fn call_view(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(user) = self.call.ask {
            return Some(self.call_question(user, cx));
        }
        let v = self.call.view.clone()?;
        let name = self.call_name(v.user);
        let picture = self.avatars.get(&v.user).filter(|_| !privacy::on()).cloned();
        let status = match &v.stage {
            Stage::Calling => tr("Вызов…", "Calling…").to_string(),
            Stage::Ringing => tr("Звонит…", "Ringing…").to_string(),
            Stage::Incoming if v.video => tr("Видеозвонок: ответим только голосом", "Video call: we answer with voice only").to_string(),
            Stage::Incoming => tr("Входящий звонок", "Incoming call").to_string(),
            Stage::Connecting if v.since.is_some() => tr("Связь пропала, переподключаемся…", "Connection lost, reconnecting…").to_string(),
            Stage::Connecting => tr("Соединение…", "Connecting…").to_string(),
            Stage::Active => crate::model::fmt_duration(v.since.map_or(0, |s| s.elapsed().as_secs() as i32)),
            Stage::Ended(why) => why.clone(),
        };
        let ended = matches!(v.stage, Stage::Ended(_));
        let round = |id: &'static str, icon: IconName, bg: u32, ink: u32| {
            div()
                .id(id)
                .size(px(48.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(c(bg))
                .cursor_pointer()
                .hover(|s| s.opacity(0.85))
                .child(mac::icon(icon, 22., ink))
        };
        let buttons = (!ended).then(|| {
            let mut row = div().flex().justify_center().gap_4();
            if v.stage == Stage::Incoming {
                row = row
                    .child(round("call-decline", IconName::PhoneOff, RED, 0xffffff).on_click(cx.listener(|this, _, _, _| this.call_request(Request::Hangup))))
                    .child(round("call-accept", IconName::Phone, GREEN, 0xffffff).on_click(cx.listener(|this, _, _, _| this.call_request(Request::Accept))));
            } else {
                let muted = v.muted;
                let (mic, bg, ink) = if muted { (IconName::MicOff, 0xffffff, 0x000000) } else { (IconName::Mic, theme::DIALOG_ACTIVE, theme::FG) };
                row = row
                    .child(round("call-mute", mic, bg, ink).on_click(cx.listener(move |this, _, _, _| this.call_request(Request::Mute(!muted)))))
                    .child(round("call-devices", IconName::Settings2, theme::DIALOG_ACTIVE, theme::FG).on_click(cx.listener(|this, _, _, cx| {
                        this.call.devices = match this.call.devices {
                            Some(_) => None,
                            None => Some((audio::device_names(true), audio::device_names(false))),
                        };
                        cx.notify();
                    })))
                    .child(round("call-hangup", IconName::PhoneOff, RED, 0xffffff).on_click(cx.listener(|this, _, _, _| this.call_request(Request::Hangup))));
            }
            row
        });
        let devices = self.call.devices.clone().filter(|_| !ended).map(|(mics, speakers)| {
            div()
                .id("call-device-list")
                .max_h(px(260.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_1()
                .child(mac::section_title(tr("Микрофон", "Microphone")))
                .children(self.device_rows(true, mics, cx))
                .child(mac::section_title(tr("Динамики", "Speakers")))
                .children(self.device_rows(false, speakers, cx))
        });
        let card = mac::sheet(300.)
            .shadow_lg()
            .occlude()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(mac::avatar(v.user, &name, picture, 44.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(name.clone()))
                            .child(div().text_sm().text_color(c(theme::SUB)).child(status)),
                    ),
            )
            .children((!v.emojis.is_empty() && !ended).then(|| {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(div().text_xl().child(v.emojis.clone()))
                    .child(div().text_xs().text_color(c(theme::SUB)).child(tr("Совпадают у вас обоих — разговор не подслушать", "If they match for both of you, the call is private")))
            }))
            .children(v.trouble.clone().filter(|_| !ended).map(|t| div().text_xs().text_color(c(RED)).child(t)))
            .children((v.stage == Stage::Incoming && settings::proxied()).then(|| div().text_xs().text_color(c(theme::SUB)).child(proxy_warning())))
            .children(v.other.map(|user| {
                let text = tf!("Звонил(а) {name}: ответили «занято»", "{name} called and got a busy signal", name = self.call_name(user));
                div().text_xs().text_color(c(theme::SUB)).child(text)
            }))
            .children(devices)
            .children(buttons);
        let card = div().absolute().top(px(64.)).right(px(12.)).child(card);
        Some(motion::enter(card, ("call", v.call as usize), theme::BOX, |el, t| el.opacity(t)).into_any_element())
    }

    fn device_rows(&self, input: bool, names: Vec<String>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let chosen = if input { settings::call_mic() } else { settings::call_speaker() };
        std::iter::once(String::new())
            .chain(names)
            .enumerate()
            .map(|(i, name)| {
                let on = name == chosen;
                let title = if name.is_empty() { tr("Как в Windows", "Windows default").to_string() } else { name.clone() };
                div()
                    .id((if input { "call-mic" } else { "call-speaker" }, i))
                    .px_2()
                    .py_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(px(8.))
                    .text_sm()
                    .cursor_pointer()
                    .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .children(on.then(|| mac::icon(IconName::Check, 16., theme::FG)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if input {
                            settings::set_call_mic(name.clone());
                        } else {
                            settings::set_call_speaker(name.clone());
                        }
                        settings::save();
                        this.call_request(Request::Devices);
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{Stage, View, running};

    #[test]
    fn a_call_counts_until_it_has_ended() {
        let view = |stage| View { call: 1, user: 2, outgoing: false, video: false, stage, emojis: String::new(), muted: false, since: None, trouble: None, other: None };
        assert!(!running(None));
        for stage in [Stage::Calling, Stage::Ringing, Stage::Incoming, Stage::Connecting, Stage::Active] {
            assert!(running(Some(&view(stage))));
        }
        assert!(!running(Some(&view(Stage::Ended(String::new())))));
    }
}
