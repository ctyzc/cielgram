//! Замеры на большом аккаунте: `CIEL_DEMO=1 CIEL_DEMO_HEAVY=1 CIEL_DEMO_PERF=файл`.
//! Окно само открывает чат, прокручивает, печатает и принимает сообщения, пишет времена и
//! закрывается (с `CIEL_PERF_STAY=1` остаётся открытым: замерить память и покой).

use std::time::{Duration, Instant};

use gpui_kit::*;

use super::{Cielgram, bench};
use crate::model::{Event, Msg};

const BIG: i64 = 999;

fn msg(chat: i64, id: i32) -> Msg {
    Msg { id, chat_id: chat, outgoing: false, sender: "Участник".into(), text: format!("Входящее сообщение номер {id}, обычной длины"), date: 1_790_000_100, reply_to: None, edited: false, spans: Vec::new(), reactions: Vec::new(), service: None, read: false, media: None, forwarded: None, deleted: false, history: Vec::new(), history_at: Vec::new(), link: None, group: None, topic: 0, sender_id: 0, views: 0, signature: String::new(), markup: None, thread: 0, replies: None, quote: None }
}

pub(super) fn start(window: &mut Window, cx: &mut Context<Cielgram>) {
    let Some(out) = std::env::var_os("CIEL_DEMO").and_then(|_| std::env::var_os("CIEL_DEMO_PERF")) else { return };
    cx.spawn_in(window, async move |this, cx| {
        let timer = cx.background_executor().clone();
        let pause = |ms| timer.timer(Duration::from_millis(ms));
        let mut report = String::new();
        // Ждём, пока окно нарисует полный список чатов.
        for _ in 0..600 {
            if bench::first_full().is_some() {
                break;
            }
            pause(50).await;
        }
        report += &format!("first full window: {:.0} ms\n", bench::first_full().unwrap_or_default());
        pause(3000).await;

        macro_rules! act {
            (|$this:ident, $window:ident, $cx:ident| $body:expr) => {
                this.update_in(cx, |$this, $window, $cx| {
                    $body;
                    $cx.notify();
                })
            };
        }

        // Открытие чата: от щелчка до кадра с перепиской.
        for (name, chat, len) in [("open big chat", BIG, 20_000), ("open small chat", 1, 30), ("reopen big chat", BIG, 20_000)] {
            let at = Instant::now();
            if act!(|this, window, cx| this.open_chat(chat, window, cx)).is_err() {
                return;
            }
            let mut took = f32::NAN;
            for _ in 0..2000 {
                pause(2).await;
                if this.update(cx, |this, _| this.selected == Some(chat) && this.shown.borrow().len() >= len).unwrap_or(false) && bench::drawn_since(at) {
                    took = at.elapsed().as_secs_f32() * 1000.;
                    break;
                }
            }
            report += &format!("{name}: {took:.0} ms\n");
            pause(2500).await;
        }

        for (name, x, lines, times) in [("scroll chat list", 150., -3., 120), ("scroll history", 700., 3., 240)] {
            bench::record();
            for _ in 0..times {
                if cx.update(|window, cx| bench::wheel(window, cx, x, 350., lines)).is_err() {
                    return;
                }
                pause(16).await;
            }
            pause(500).await;
            report += &bench::recorded(name);
        }

        let _ = act!(|this, window, cx| this.compose.update(cx, |s, cx| s.focus(window, cx)));
        pause(500).await;
        bench::record();
        let mut typing = Vec::new();
        for i in 0..80 {
            let key = Keystroke::parse(if i % 6 == 5 { "space" } else { "a" }).expect("key");
            let at = Instant::now();
            if cx.update(|window, cx| window.dispatch_keystroke(key, cx)).is_err() {
                return;
            }
            typing.push(at.elapsed().as_secs_f32() * 1000.);
            pause(30).await;
        }
        report += &bench::summary("typing key handling", &mut typing);
        report += &bench::recorded("typing");
        let typed = this.update(cx, |this, cx| this.compose.read(cx).value().len()).unwrap_or(0);
        report += &format!("typed chars: {typed}\n");
        let _ = act!(|this, window, cx| this.compose.update(cx, |s, cx| s.set_value("", window, cx)));

        // Входящие подряд: в открытый чат и в другие.
        for (name, other) in [("incoming into open chat", false), ("incoming into other chats", true)] {
            bench::record();
            let mut handled = Vec::new();
            for i in 0..100 {
                let chat = if other { 1000 + 1 + (i as i64 * 37) % 900 } else { BIG };
                let m = msg(chat, 100_000 + i + if other { 1000 } else { 0 });
                let at = Instant::now();
                if act!(|this, window, cx| this.on_event(Event::New(m), window, cx)).is_err() {
                    return;
                }
                handled.push(at.elapsed().as_secs_f32() * 1000.);
                pause(25).await;
            }
            pause(600).await;
            report += &bench::summary(&format!("{name}, handling"), &mut handled);
            report += &bench::recorded(name);
        }

        // Картинки, доезжающие по одной, как при прокрутке настоящего чата.
        bench::record();
        let mut handled = Vec::new();
        let path = std::env::temp_dir().join("cielgram-rs-demo-photo-26.png");
        for i in 0..100 {
            let id = 20_000 - i * 15;
            let at = Instant::now();
            if act!(|this, window, cx| this.on_event(Event::MediaReady { chat: BIG, id, path: path.clone() }, window, cx)).is_err() {
                return;
            }
            handled.push(at.elapsed().as_secs_f32() * 1000.);
            pause(10).await;
        }
        pause(500).await;
        report += &bench::summary("photo arrived, handling", &mut handled);
        report += &bench::recorded("photos arriving");

        let _ = std::fs::write(&out, report);
        if std::env::var_os("CIEL_PERF_STAY").is_none() {
            let _ = this.update(cx, |_, cx| cx.quit());
        }
    })
    .detach();
}
