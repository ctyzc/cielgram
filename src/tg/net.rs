//! Есть ли связь: раз в несколько секунд спрашиваем сервер и говорим об этом окну.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use grammers_client::{Client, tl};
use grammers_mtsender::InvocationError;

use super::{Event, Tx};
use crate::model::Link;

/// Сколько ждать ответа на пинг: занятая большой отправкой связь отвечает не сразу.
const ANSWER: Duration = Duration::from_secs(10);

/// Сколько передача может стоять на месте, прежде чем молчание сервера снова что-то значит.
const STALL: u64 = 120_000;
static TRANSFERS: AtomicUsize = AtomicUsize::new(0);
/// Когда в последний раз ушла или пришла часть файла.
static MOVED: AtomicU64 = AtomicU64::new(0);

fn millis() -> u64 {
    static START: std::sync::LazyLock<std::time::Instant> = std::sync::LazyLock::new(std::time::Instant::now);
    START.elapsed().as_millis() as u64
}

/// Есть ли связь у открытого аккаунта.
static UP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(super) fn up() -> bool {
    UP.load(Ordering::SeqCst)
}

/// Новый поток ещё ни до кого не достучался.
pub(super) fn reset() {
    UP.store(false, Ordering::SeqCst);
}

/// Идущая передача файла. На медленной связи ответ на пинг стоит в очереди за её частями,
/// и по двум промахам соединение рвать нельзя: загрузка начиналась бы заново без конца.
pub(super) struct Transfer;

impl Transfer {
    pub(super) fn new() -> Self {
        TRANSFERS.fetch_add(1, Ordering::SeqCst);
        moved();
        Self
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        TRANSFERS.fetch_sub(1, Ordering::SeqCst);
    }
}

pub(super) fn moved() {
    MOVED.store(millis(), Ordering::SeqCst);
}

fn patient(transfers: usize, still_for: u64) -> bool {
    transfers > 0 && still_for < STALL
}

/// Сбой связи, а не ответ сервера: тот же запрос стоит повторить.
pub(super) fn is_network(error: &InvocationError) -> bool {
    matches!(error, InvocationError::Io(_) | InvocationError::Dropped(_) | InvocationError::Transport(_))
}

/// Ответил ли сервер. Отказ сервера — тоже ответ: связь есть.
pub(super) async fn ping(client: &Client) -> bool {
    match tokio::time::timeout(ANSWER, client.invoke(&tl::functions::Ping { ping_id: super::outbox::random_id() })).await {
        Ok(Ok(_)) => true,
        Ok(Err(e)) => !is_network(&e),
        Err(_) => false,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Nothing,
    /// Связь пропала: сказать окну и бросить мёртвое соединение.
    Lost,
    /// Связь вернулась: дочитать пропущенное.
    Back,
}

/// Один промах ещё не обрыв, два подряд — уже да.
#[derive(Default)]
struct Watch {
    misses: u8,
    offline: bool,
}

impl Watch {
    fn step(&mut self, answered: bool) -> Step {
        if answered {
            self.misses = 0;
            return if std::mem::take(&mut self.offline) { Step::Back } else { Step::Nothing };
        }
        self.misses = self.misses.saturating_add(1);
        if self.misses >= 2 && !self.offline {
            self.offline = true;
            return Step::Lost;
        }
        Step::Nothing
    }

    fn pause(&self) -> Duration {
        Duration::from_secs(if self.offline || self.misses > 0 { 3 } else { 10 })
    }
}

/// Перед первым запросом: без сети не падаем с ошибкой, а ждём её.
pub(super) async fn wait_for_server(client: &Client, tx: &Tx) {
    let _ = tx.send(Event::Net(Link::Connecting)).await;
    while !ping(client).await {
        let _ = tx.send(Event::Net(Link::Waiting)).await;
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    UP.store(true, Ordering::SeqCst);
    let _ = tx.send(Event::Net(Link::Online)).await;
}

/// Следит за связью до конца работы. `drop_connection` рвёт зависшее соединение,
/// `catch_up` просит перечитать список чатов.
pub(super) async fn watch(client: Client, tx: Tx, drop_connection: impl Fn() + Send + 'static, catch_up: impl Fn() + Send + 'static) {
    let mut watch = Watch::default();
    loop {
        tokio::time::sleep(watch.pause()).await;
        let answered = ping(&client).await;
        // Промах, пока файл движется, не в счёт.
        if !answered && !watch.offline && patient(TRANSFERS.load(Ordering::SeqCst), millis().saturating_sub(MOVED.load(Ordering::SeqCst))) {
            continue;
        }
        match watch.step(answered) {
            Step::Nothing => {}
            Step::Lost => {
                UP.store(false, Ordering::SeqCst);
                let _ = tx.send(Event::Net(Link::Waiting)).await;
                drop_connection();
            }
            Step::Back => {
                UP.store(true, Ordering::SeqCst);
                let _ = tx.send(Event::Net(Link::Updating)).await;
                // Этим запросом новое соединение подписывается на обновления.
                let _ = tokio::time::timeout(ANSWER, client.invoke(&tl::functions::updates::GetState {})).await;
                catch_up();
                let _ = tx.send(Event::Net(Link::Online)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{STALL, Step, Watch, patient};

    #[test]
    fn a_moving_file_is_not_a_dead_link() {
        assert!(patient(1, 0) && patient(2, STALL - 1));
        assert!(!patient(0, 0), "nothing is being sent");
        assert!(!patient(1, STALL), "the file stopped moving");
    }

    #[test]
    fn two_misses_lose_the_link_and_one_answer_brings_it_back() {
        let mut w = Watch::default();
        let steps: Vec<Step> = [true, false, true, false, false, false, true, true].into_iter().map(|ok| w.step(ok)).collect();
        use Step::{Back, Lost, Nothing};
        assert_eq!(steps, [Nothing, Nothing, Nothing, Nothing, Lost, Nothing, Back, Nothing]);
    }
}
