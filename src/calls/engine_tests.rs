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
        self.shared.lock().unwrap().discards.push((seconds, why));
        self.tell(Update::Discarded { id: peer.id, why });
        Ok(())
    }
}

struct Side {
    input: mpsc::UnboundedSender<Input>,
    views: Arc<Mutex<Vec<View>>>,
    heard: Arc<Heard>,
}

impl Side {
    fn ask(&self, r: Request) {
        let _ = self.input.send(Input::Request(r));
    }

    fn last(&self) -> Option<View> {
        self.views.lock().unwrap().last().cloned()
    }

    fn wait(&self, what: &str, ok: impl Fn(&View) -> bool) -> View {
        let started = std::time::Instant::now();
        loop {
            if let Some(v) = self.last().filter(|v| ok(v)) {
                return v;
            }
            assert!(started.elapsed() < Duration::from_secs(20), "waiting for {what}, last: {:?}", self.last());
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Пользователи 1 и 2.
fn pair() -> (Side, Side, Arc<Mutex<Exchange>>) {
    pair_with(true)
}

fn pair_with(p2p: bool) -> (Side, Side, Arc<Mutex<Exchange>>) {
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
        assert!(started.elapsed() < Duration::from_secs(20), "caller hears {one}, callee hears {two}");
        std::thread::sleep(Duration::from_millis(50));
    }

    // Выключенный микрофон: другая сторона перестаёт слышать тон.
    a.ask(Request::Mute(true));
    a.wait("muted", |v| v.muted);
    std::thread::sleep(Duration::from_millis(800));
    let before = b.heard.loud.load(Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(500));
    let during = b.heard.loud.load(Ordering::Relaxed) - before;
    assert!(during < 500, "still heard after mute: {during}");
    a.ask(Request::Mute(false));
    std::thread::sleep(Duration::from_millis(1000));
    assert!(b.heard.loud.load(Ordering::Relaxed) - before > 5_000, "not heard after unmute");

    a.ask(Request::Hangup);
    a.wait("caller ended", |v| matches!(v.stage, Stage::Ended(_)));
    b.wait("callee ended", |v| matches!(v.stage, Stage::Ended(_)));
    let discards = shared.lock().unwrap().discards.clone();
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
    assert_eq!(shared.lock().unwrap().discards, [(0, Why::Busy)]);

    a.ask(Request::Start { user: 2 });
    let second = b.wait("second incoming", |v| v.stage == Stage::Incoming);
    // Ещё один звонок, пока этот звонит: занято, окно не меняется.
    let other = Peer { id: 99, access_hash: 1 };
    let _ = b.input.send(Input::Update(Update::Requested { peer: other, user: 3, g_a_hash: vec![0; 32], video: false, date: now() }));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(b.last().unwrap().call, second.call);
    assert_eq!(shared.lock().unwrap().discards.last(), Some(&(0, Why::Busy)));
    a.ask(Request::Hangup);
    b.wait("cancelled by caller", |v| v.call == second.call && matches!(v.stage, Stage::Ended(_)));
    assert_eq!(shared.lock().unwrap().discards.last(), Some(&(0, Why::Missed)));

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
