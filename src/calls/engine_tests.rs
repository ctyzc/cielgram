//! Два ядра звонков в одном процессе и придуманный сервер между ними: настоящая ntgcalls,
//! настоящее соединение по своей сети, но без Telegram, аккаунтов и звуковых устройств.

// Не `*`: вместе с ним пришёл бы макрос `test` из gpui.
use super::{Agreed, Dh, Input, Peer, Server, Sound, Update, Why, run};
use crate::calls::audio::Heard;
use crate::calls::{Request, Stage, View};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

/// Простое число из RFC 3526 (2048 бит): годится только для проверки.
const P: &str = "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7EDEE386BFB5A899FA5AE9F24117C4B1FE649286651ECE45B3DC2007CB8A163BF0598DA48361C55D39A69163FA8FD24CF5F83655D23DCA3AD961C62F356208552BB9ED529077096966D670C354E4ABC9804F1746C08CA18217C32905E462E36CE3BE39E772C180E86039B2783A2EC07A28FB5C55DF06F4C52C9DE2BCBF6955817183995497CEA956AE515D2261898FA051015728E5A8AACAA68FFFFFFFFFFFFFFFF";

const CALL: Peer = Peer { id: 77, access_hash: 5 };

#[derive(Default)]
struct Exchange {
    g_a_hash: Vec<u8>,
    g_b: Vec<u8>,
    discards: Vec<(u32, Why)>,
    /// Неполадки: сколько сервер тянет с requestCall, сколько раз подряд не принимает
    /// discardCall и чей discardCall до другой стороны не доходит вовсе.
    /// Сервер не отвечает на `request`, пока это не снимут.
    hold_request: bool,
    failing_discards: u32,
    lost_discards_of: Option<i64>,
}

struct Fake {
    other: mpsc::UnboundedSender<Input>,
    other_id: i64,
    /// Разрешено ли соединяться напрямую.
    p2p: bool,
    shared: Arc<Mutex<Exchange>>,
}

impl Fake {
    fn tell(&self, u: Update) {
        let _ = self.other.send(Input::Update(u));
    }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

impl Server for Fake {
    async fn dh(&self) -> anyhow::Result<Dh> {
        let p = (0..P.len()).step_by(2).map(|i| u8::from_str_radix(&P[i..i + 2], 16).unwrap()).collect();
        let mut random = vec![0; 256];
        getrandom::fill(&mut random).map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(Dh { g: 2, p, random })
    }
    async fn request(&self, user: i64, g_a_hash: Vec<u8>, versions: Vec<String>) -> anyhow::Result<Peer> {
        assert_eq!(user, self.other_id);
        assert!(!versions.is_empty());
        while self.shared.lock().unwrap().hold_request {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        self.shared.lock().unwrap().g_a_hash = g_a_hash.clone();
        // Для другой стороны мы — собеседник с другим номером.
        self.tell(Update::Requested { peer: CALL, user: 3 - self.other_id, g_a_hash, video: false, date: now() });
        Ok(CALL)
    }
    async fn received(&self, peer: Peer) -> anyhow::Result<()> {
        self.tell(Update::Ringing { id: peer.id });
        Ok(())
    }
    async fn accept(&self, peer: Peer, g_b: Vec<u8>, _versions: Vec<String>) -> anyhow::Result<()> {
        self.shared.lock().unwrap().g_b = g_b.clone();
        self.tell(Update::Accepted { id: peer.id, g_b });
        Ok(())
    }
    async fn confirm(&self, peer: Peer, g_a: Vec<u8>, fingerprint: i64, versions: Vec<String>) -> anyhow::Result<Agreed> {
        let agreed = Agreed { g_a, fingerprint, endpoints: Vec::new(), versions, p2p: self.p2p, custom: None };
        self.tell(Update::Established { id: peer.id, agreed: agreed.clone() });
        Ok(agreed)
    }
    async fn signal(&self, peer: Peer, data: Vec<u8>) -> anyhow::Result<()> {
        self.tell(Update::Signaling { id: peer.id, data });
        Ok(())
    }
    async fn discard(&self, peer: Peer, seconds: u32, why: Why) -> anyhow::Result<()> {
        {
            let mut shared = self.shared.lock().unwrap();
            if shared.failing_discards > 0 {
                shared.failing_discards -= 1;
                anyhow::bail!("network is down");
            }
            // Сторона, чей это `discard`, — не та, которой он адресован.
            if shared.lost_discards_of == Some(3 - self.other_id) {
                return Ok(());
            }
            shared.discards.push((seconds, why));
        }
        self.tell(Update::Discarded { id: peer.id, why });
        Ok(())
    }
}

struct Side {
    input: mpsc::UnboundedSender<Input>,
    views: Arc<Mutex<Vec<View>>>,
    heard: Arc<Heard>,
}

impl Drop for Side {
    /// Тесты не должны кончаться, пока звонок ещё закрывается: выход в этот миг роняет ntgcalls.
    fn drop(&mut self) {
        let (done, wait) = std::sync::mpsc::channel();
        if self.input.send(Input::Shutdown(done)).is_ok() {
            let _ = wait.recv_timeout(Duration::from_secs(PATIENCE));
        }
    }
}

impl Side {
    fn ask(&self, r: Request) {
        let _ = self.input.send(Input::Request(r));
    }

    fn last(&self) -> Option<View> {
        self.views.lock().unwrap().last().cloned()
    }

    fn wait(&self, what: &str, ok: impl Fn(&View) -> bool) -> View {
        self.wait_for(PATIENCE, what, ok)
    }

    fn ended(&self) -> String {
        match self.wait("the end", |v| matches!(v.stage, Stage::Ended(_))).stage {
            Stage::Ended(why) => why,
            _ => unreachable!(),
        }
    }

    fn close(&self) {
        let (done, wait) = std::sync::mpsc::channel();
        let _ = self.input.send(Input::Shutdown(done));
        wait.recv_timeout(Duration::from_secs(PATIENCE)).expect("shutdown");
    }

    fn wait_for(&self, seconds: u64, what: &str, ok: impl Fn(&View) -> bool) -> View {
        let started = std::time::Instant::now();
        loop {
            if let Some(v) = self.last().filter(|v| ok(v)) {
                return v;
            }
            assert!(started.elapsed() < Duration::from_secs(seconds), "waiting for {what}, last: {:?}", self.last());
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Первый звонок в процессе поднимает всю библиотеку, и на занятой машине это больше десяти
/// секунд. Делаем это один раз до того, как тесты начнут отсчитывать свои сроки; остальные ждут.
/// Иначе тест может кончиться посреди проверки кодировщиков, и выход из программы уронит её.
fn warm_up() {
    static WARM: std::sync::Once = std::sync::Once::new();
    WARM.call_once(|| {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let mut link = ntgcalls::NTgCalls::new();
            link.create_p2p_call(1).await.expect("ntgcalls starts");
        });
    });
}

/// Это сроки «уже точно сломалось», а не то, что проверяется: щедрые, чтобы не зависеть от нагрузки.
const PATIENCE: u64 = 60;

/// Пользователи 1 и 2.
fn pair() -> (Side, Side, Arc<Mutex<Exchange>>) {
    pair_with(true)
}

fn pair_with(p2p: bool) -> (Side, Side, Arc<Mutex<Exchange>>) {
    warm_up();
    let shared: Arc<Mutex<Exchange>> = Default::default();
    let (a_tx, a_rx) = mpsc::unbounded_channel();
    let (b_tx, b_rx) = mpsc::unbounded_channel();
    let side = |input: &mpsc::UnboundedSender<Input>, rx, other: &mpsc::UnboundedSender<Input>, other_id| {
        let views: Arc<Mutex<Vec<View>>> = Default::default();
        let heard: Arc<Heard> = Default::default();
        let server = Arc::new(Fake { other: other.clone(), other_id, p2p, shared: shared.clone() });
        let (into, sound) = (views.clone(), Sound::Synthetic(heard.clone()));
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            rt.block_on(run(server, sound, rx, move |v| into.lock().unwrap().push(v)));
        });
        Side { input: input.clone(), views, heard }
    };
    let a = side(&a_tx, a_rx, &b_tx, 2);
    let b = side(&b_tx, b_rx, &a_tx, 1);
    (a, b, shared)
}

#[test]
fn a_call_is_answered_heard_and_hung_up() {
    let (a, b, shared) = pair();
    a.ask(Request::Start { user: 2 });
    let incoming = b.wait("incoming", |v| v.stage == Stage::Incoming);
    assert!(!incoming.outgoing && incoming.user == 1);
    a.wait("ringing", |v| v.stage == Stage::Ringing);
    b.ask(Request::Accept);
    let one = a.wait("caller active", |v| v.stage == Stage::Active);
    let two = b.wait("callee active", |v| v.stage == Stage::Active);
    assert!(!one.emojis.is_empty());
    assert_eq!(one.emojis, two.emojis, "both sides show the same key");
    // Ждём сам звук, а не срок: под нагрузкой всего набора тестов он копится медленнее.
    let started = std::time::Instant::now();
    while a.heard.loud.load(Ordering::Relaxed) <= 10_000 || b.heard.loud.load(Ordering::Relaxed) <= 10_000 {
        let (one, two) = (a.heard.loud.load(Ordering::Relaxed), b.heard.loud.load(Ordering::Relaxed));
        assert!(started.elapsed() < Duration::from_secs(PATIENCE), "caller hears {one}, callee hears {two}");
        std::thread::sleep(Duration::from_millis(50));
    }

    // Выключенный микрофон: другая сторона перестаёт слышать тон.
    a.ask(Request::Mute(true));
    a.wait("muted", |v| v.muted);
    // Уже отправленное доигрывает не сразу: ждём тишины, которая держится полторы секунды.
    // Если микрофон не выключился, тон идёт без перерыва и такой тишины не будет.
    let started = std::time::Instant::now();
    let (mut before, mut since) = (b.heard.loud.load(Ordering::Relaxed), std::time::Instant::now());
    while since.elapsed() < Duration::from_millis(1500) {
        std::thread::sleep(Duration::from_millis(50));
        let now = b.heard.loud.load(Ordering::Relaxed);
        if now - before >= 500 {
            (before, since) = (now, std::time::Instant::now());
        }
        assert!(started.elapsed() < Duration::from_secs(PATIENCE), "still heard after mute");
    }
    a.ask(Request::Mute(false));
    let started = std::time::Instant::now();
    while b.heard.loud.load(Ordering::Relaxed) - before <= 5_000 {
        assert!(started.elapsed() < Duration::from_secs(PATIENCE), "not heard after unmute");
        std::thread::sleep(Duration::from_millis(50));
    }

    a.ask(Request::Hangup);
    a.wait("caller ended", |v| matches!(v.stage, Stage::Ended(_)));
    b.wait("callee ended", |v| matches!(v.stage, Stage::Ended(_)));
    let discards = told(&shared, 1);
    assert_eq!(discards.len(), 1);
    assert_eq!(discards[0].1, Why::Hangup);
    assert!(discards[0].0 >= 1);
}

#[test]
fn declined_cancelled_and_busy_calls_end() {
    let (a, b, shared) = pair();
    a.ask(Request::Start { user: 2 });
    b.wait("incoming", |v| v.stage == Stage::Incoming);
    b.ask(Request::Hangup);
    a.wait("caller sees decline", |v| matches!(v.stage, Stage::Ended(_)));
    b.wait("callee closed", |v| matches!(v.stage, Stage::Ended(_)));
    assert_eq!(told(&shared, 1), [(0, Why::Busy)]);

    a.ask(Request::Start { user: 2 });
    let second = b.wait("second incoming", |v| v.stage == Stage::Incoming);
    // Ещё один звонок, пока этот звонит: занято, окно не меняется.
    let other = Peer { id: 99, access_hash: 1 };
    let _ = b.input.send(Input::Update(Update::Requested { peer: other, user: 3, g_a_hash: vec![0; 32], video: false, date: now() }));
    let noted = b.wait("a note about the second caller", |v| v.other == Some(3));
    assert_eq!((noted.call, noted.stage), (second.call, Stage::Incoming));
    assert_eq!(told(&shared, 2).last(), Some(&(0, Why::Busy)));
    a.ask(Request::Hangup);
    b.wait("cancelled by caller", |v| v.call == second.call && matches!(v.stage, Stage::Ended(_)));
    assert_eq!(told(&shared, 3).last(), Some(&(0, Why::Missed)));

    // Давний звонок из догрузки обновлений не должен зазвонить.
    let count = b.views.lock().unwrap().len();
    let _ = b.input.send(Input::Update(Update::Requested { peer: other, user: 3, g_a_hash: vec![0; 32], video: false, date: now() - 1000 }));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(b.views.lock().unwrap().len(), count);
}

/// На этом держится защита адреса при прокси: без прямого соединения и без серверов-посредников
/// звонку соединиться нечем.
#[test]
fn without_p2p_nothing_connects_directly() {
    let (a, b, _) = pair_with(false);
    a.ask(Request::Start { user: 2 });
    b.wait("incoming", |v| v.stage == Stage::Incoming);
    b.ask(Request::Accept);
    a.wait("connecting", |v| v.stage == Stage::Connecting && !v.emojis.is_empty());
    std::thread::sleep(Duration::from_secs(5));
    for side in [&a, &b] {
        assert!(side.views.lock().unwrap().iter().all(|v| v.stage != Stage::Active), "connected directly");
    }
    a.ask(Request::Hangup);
}

/// Дожидается, пока сервер получит столько «трубку положили».
fn told(shared: &Mutex<Exchange>, count: usize) -> Vec<(u32, Why)> {
    let started = std::time::Instant::now();
    loop {
        let discards = shared.lock().unwrap().discards.clone();
        if discards.len() >= count {
            return discards;
        }
        assert!(started.elapsed() < Duration::from_secs(PATIENCE), "discards: {discards:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn talking(a: &Side, b: &Side) {
    a.ask(Request::Start { user: 2 });
    b.wait("incoming", |v| v.stage == Stage::Incoming);
    b.ask(Request::Accept);
    a.wait("caller active", |v| v.stage == Stage::Active);
    b.wait("callee active", |v| v.stage == Stage::Active);
}

#[test]
fn an_unanswered_call_ends_on_both_sides() {
    let (a, b, shared) = pair();
    a.ask(Request::Start { user: 2 });
    b.wait("incoming", |v| v.stage == Stage::Incoming);
    assert_eq!(a.ended(), "Нет ответа");
    b.ended();
    assert!(told(&shared, 1).contains(&(0, Why::Missed)));
}

#[test]
fn a_silent_server_gives_a_message_and_a_late_call_is_cancelled() {
    let (a, _b, shared) = pair();
    shared.lock().unwrap().hold_request = true;
    a.ask(Request::Start { user: 2 });
    assert!(a.ended().contains("нет связи с Telegram"));

    // Трубку положили, пока запрос ещё шёл: окно закрывается сразу, а звонок,
    // который сервер всё же создал, отменяется.
    let first = a.last().unwrap().call;
    a.ask(Request::Start { user: 2 });
    a.wait("calling", |v| v.call != first && v.stage == Stage::Calling);
    a.ask(Request::Hangup);
    // Сервер всё ещё молчит. Жди окно его ответа, вышло бы «нет связи», а не «отменён».
    assert_eq!(a.ended(), "Звонок отменён");
    assert!(shared.lock().unwrap().discards.is_empty());
    shared.lock().unwrap().hold_request = false;
    // Отменяются оба запроса, дошедшие до сервера с опозданием: и первый, и этот.
    assert_eq!(told(&shared, 2), [(0, Why::Missed), (0, Why::Missed)]);
}

#[test]
fn hanging_up_without_network_reaches_the_server_later() {
    let (a, b, shared) = pair();
    talking(&a, &b);
    shared.lock().unwrap().failing_discards = 2;
    a.ask(Request::Hangup);
    a.ended();
    assert_eq!(told(&shared, 1)[0].1, Why::Hangup);
    b.ended();
}

#[test]
fn sleep_ends_the_call_with_a_message() {
    let (a, b, shared) = pair();
    talking(&a, &b);
    let _ = a.input.send(Input::Woke);
    assert!(a.ended().contains("засыпал"));
    assert_eq!(told(&shared, 1)[0].1, Why::Disconnect);
    assert_eq!(b.ended(), "Соединение оборвалось");
}

#[test]
fn closing_the_program_hangs_up_before_it_returns() {
    let (a, b, shared) = pair();
    talking(&a, &b);
    a.close();
    assert_eq!(shared.lock().unwrap().discards.len(), 1, "told before closing");
    b.ended();
}

/// Собеседник пропал без слова, как при обрыве сети: библиотека сама замечает это
/// и через двадцать секунд сдаётся.
#[test]
fn a_vanished_peer_ends_the_call() {
    let (a, b, shared) = pair();
    talking(&a, &b);
    shared.lock().unwrap().lost_discards_of = Some(2);
    b.close();
    a.wait_for(PATIENCE, "reconnecting", |v| v.stage == Stage::Connecting && v.since.is_some());
    let over = a.wait_for(2 * PATIENCE, "given up", |v| matches!(v.stage, Stage::Ended(_)));
    assert_eq!(over.stage, Stage::Ended("Соединение оборвалось".into()));
    assert_eq!(told(&shared, 1).last().unwrap().1, Why::Disconnect);
}
