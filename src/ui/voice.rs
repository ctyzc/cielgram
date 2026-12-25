//! Голосовое в строке ввода: запись, отмена, отправка.

use std::time::{Duration, Instant};

use gpui_kit::{assets::IconName, *};

use super::{Cielgram, mac};
use crate::lang::tr;
use crate::model::{Cmd, Voice, fmt_duration};
use crate::theme::{self, c};
use crate::voice::{self, Recorder};

/// Идущая запись: кому она и чем пишется.
pub(super) struct Recording {
    pub chat: i64,
    /// Тема форума, в которой начали запись.
    pub topic: Option<i32>,
    recorder: Recorder,
    /// Кнопка микрофона ещё зажата: с какого момента.
    pub held: Option<Instant>,
}

/// Отпустили раньше — это щелчок, запись идёт дальше; позже — отправляем.
const HOLD: Duration = Duration::from_millis(500);

/// Голосовое, которое не ушло: ждёт повтора или удаления.
pub(super) struct Unsent {
    pub chat: i64,
    pub reply_to: Option<i32>,
    pub voice: Voice,
}

impl Cielgram {
    pub(super) fn start_voice(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.selected else { return };
        self.error = None;
        self.emoji_open = false;
        self.stop_circle(cx);
        // В демо-режиме настоящий микрофон не открывается никогда.
        let recorder = Recorder::start(std::env::var_os("CIEL_DEMO").is_some());
        self.voice = Some(Recording { chat, topic: self.topic_root(), recorder, held: Some(Instant::now()) });
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let Ok(true) = this.update(cx, |this, cx| this.voice_tick(cx)) else { break };
            }
        })
        .detach();
        cx.notify();
    }

    /// Обновляет строку записи; `false` — записывать больше нечего.
    fn voice_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(rec) = &self.voice else { return false };
        if let Some(e) = rec.recorder.error() {
            self.voice = None;
            self.error = Some(tf!("Не удалось записать: {e}", "Could not record: {e}"));
        } else if crate::tray::hidden() {
            // Окно убрали в трей: тайком не записываем.
            self.voice = None;
        }
        cx.notify();
        self.voice.is_some()
    }

    pub(super) fn cancel_voice(&mut self, cx: &mut Context<Self>) {
        self.voice = None;
        cx.notify();
    }

    /// Отпустили кнопку мыши после нажатия на микрофон.
    fn release_voice(&mut self, cx: &mut Context<Self>) {
        let held = self.voice.as_mut().and_then(|r| r.held.take());
        if held.is_some_and(|since| since.elapsed() >= HOLD) {
            self.send_voice(cx);
        }
    }

    fn send_voice(&mut self, cx: &mut Context<Self>) {
        let Some(rec) = self.voice.take() else { return };
        let reply_to = self.take_reply();
        let chat = rec.chat;
        let (samples, rate) = rec.recorder.finish();
        let work = cx.background_executor().spawn(async move { voice::save(samples, rate) });
        cx.spawn(async move |this, cx| {
            let done = work.await;
            this.update(cx, |this, cx| {
                match done {
                    Ok(voice) => {
                        let _ = this.dispatch(Cmd::SendVoice { chat, voice, reply_to });
                    }
                    Err(e) => this.error = Some(tf!("Не отправлено: {e}", "Not sent: {e}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Строка вместо поля ввода, пока идёт запись.
    pub(super) fn recording_bar(&self, rec: &Recording, cx: &mut Context<Self>) -> Div {
        let bars = rec.recorder.levels(40).into_iter().map(|level| {
            div().w(px(3.)).flex_none().rounded_full().h(px(3. + level.sqrt() * 22.)).bg(c(theme::SUB))
        });
        div()
            .flex_none()
            .px_3()
            .pt_1()
            .pb_2()
            .flex()
            .items_center()
            .gap_2()
            // Отпустить зажатую кнопку можно где угодно: внутри строки или мимо неё.
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.release_voice(cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.release_voice(cx)))
            .child(
                mac::round_button("voice-cancel", IconName::Trash, false)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_voice(cx)))
                    // Зажали микрофон и отпустили на корзине: запись не нужна.
                    .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| {
                        if this.voice.as_ref().is_some_and(|r| r.held.is_some()) {
                            cx.stop_propagation();
                            this.cancel_voice(cx);
                        }
                    })),
            )
            .child(
                mac::capsule()
                    .flex_1()
                    .min_w_0()
                    .h(px(44.))
                    .px_4()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().size(px(10.)).flex_none().rounded_full().bg(c(theme::RED)))
                    .child(div().flex_none().child(fmt_duration(rec.recorder.seconds() as i32)))
                    .child(div().flex_1().min_w_0().h_full().overflow_hidden().flex().items_center().justify_end().gap(px(2.)).children(bars)),
            )
            .child(mac::round_button("voice-send", IconName::ArrowUp, true).on_click(cx.listener(|this, _, _, cx| this.send_voice(cx))))
    }

    /// Полоска над полем ввода, если голосовое в этот чат не ушло.
    pub(super) fn unsent_voice_strip(&self, chat: i64, cx: &mut Context<Self>) -> Option<Div> {
        let unsent = self.unsent_voice.as_ref().filter(|u| u.chat == chat)?;
        let text = tf!("Голосовое не отправлено ({})", "Voice message not sent ({})", fmt_duration(unsent.voice.seconds as i32));
        Some(
            div()
                .mx_3()
                .py_1()
                .flex()
                .items_center()
                .gap_3()
                .text_sm()
                .child(div().flex_1().min_w_0().truncate().text_color(c(theme::SUB)).child(text))
                .child(mac::link("voice-retry", tr("Повторить", "Retry")).on_click(cx.listener(|this, _, _, cx| {
                    if let Some(u) = this.unsent_voice.take() {
                        this.error = None;
                        let _ = this.dispatch(Cmd::SendVoice { chat: u.chat, voice: u.voice, reply_to: u.reply_to });
                    }
                    cx.notify();
                })))
                .child(mac::link("voice-drop", tr("Удалить", "Delete")).on_click(cx.listener(|this, _, _, cx| {
                    if let Some(u) = this.unsent_voice.take() {
                        let _ = std::fs::remove_file(u.voice.path);
                    }
                    cx.notify();
                }))),
        )
    }
}
