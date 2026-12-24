//! Вопрос перед закрытием, пока отправленное ещё не ушло.

use crate::lang::tr;
use gpui_kit::*;

use super::{Cielgram, mac};
use crate::theme::{self, c};
use crate::tg::unsent;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Leave {
    Close,
    Restart,
}

impl Cielgram {
    /// Можно ли уходить прямо сейчас. Если нет, на экране появляется вопрос.
    pub(crate) fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        self.may_leave(Leave::Close, cx)
    }

    /// `false` — ждём ответа; после согласия программа закроется сама.
    pub(super) fn may_leave(&mut self, how: Leave, cx: &mut Context<Self>) -> bool {
        if unsent::count() == 0 {
            if how == Leave::Restart {
                crate::RESTART.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            cx.quit();
            return true;
        }
        self.leaving = Some(how);
        cx.notify();
        false
    }

    pub(super) fn leave_view(&self, cx: &mut Context<Self>) -> Option<Div> {
        let how = self.leaving?;
        let text = if unsent::count() == 0 {
            tr("Всё отправлено.", "Everything has been sent.")
        } else {
            tr("Не всё отправлено. Если закрыть сейчас, это пропадёт.", "Not everything has been sent. If you close now, it will be lost.")
        };
        let go = match how {
            Leave::Close => tr("Всё равно закрыть", "Close anyway"),
            Leave::Restart => tr("Всё равно перезапустить", "Restart anyway"),
        };
        Some(
            div().absolute().inset_0().occlude().bg(rgba(0x000000aa)).flex().items_center().justify_center().child(
                div()
                    .w(px(360.))
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .rounded(px(theme::R_BOX))
                    .bg(c(theme::DIALOG_OVER))
                    .text_color(c(theme::FG))
                    .child(text)
                    .child(mac::primary("leave-stay", tr("Подождать", "Wait")).on_click(cx.listener(|this, _, _, cx| {
                        this.leaving = None;
                        cx.notify();
                    })))
                    .child(mac::link("leave-go", go).on_click(cx.listener(move |_, _, _, cx| {
                        if how == Leave::Restart {
                            crate::RESTART.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                        cx.quit();
                    }))),
            ),
        )
    }
}
