//! Сколько отправленного из окна ещё не ушло: с этим нельзя закрываться молча.

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::model::Cmd;

static COUNT: AtomicUsize = AtomicUsize::new(0);

/// Команды, которые пропадут, если закрыть программу до их выполнения.
pub fn counts(cmd: &Cmd) -> bool {
    matches!(cmd, Cmd::Send { .. } | Cmd::Forward { .. } | Cmd::ForwardMany { .. } | Cmd::SendSticker { .. } | Cmd::SendFiles { .. } | Cmd::SendVoice { .. })
}

/// Окно отдало команду потоку Telegram.
pub fn queued(cmd: &Cmd) {
    if counts(cmd) {
        COUNT.fetch_add(1, Ordering::SeqCst);
    }
}

/// Поток аккаунта остановлен: всё, что стояло в его очереди, уже никуда не уйдёт.
pub fn reset() {
    COUNT.store(0, Ordering::SeqCst);
}

pub fn count() -> usize {
    COUNT.load(Ordering::SeqCst)
}

/// Живёт, пока команда выполняется: чем бы она ни кончилась, она больше не ждёт.
pub(super) struct Guard(bool);

impl Guard {
    pub(super) fn of(cmd: &Cmd) -> Self {
        Self(counts(cmd))
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if self.0 {
            let _ = COUNT.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_sent_counts_until_it_is_done() {
        let send = Cmd::Send { chat: 1, text: "a".into(), reply_to: None, quote: None };
        assert!(!counts(&Cmd::OpenChat(1)));
        let before = count();
        queued(&send);
        queued(&Cmd::OpenChat(1));
        assert_eq!(count(), before + 1);
        drop(Guard::of(&send));
        assert_eq!(count(), before);
        // Очередь брошенного потока не висит на следующем аккаунте.
        queued(&send);
        reset();
        assert_eq!(count(), 0);
        drop(Guard::of(&send));
        assert_eq!(count(), 0);
    }
}
