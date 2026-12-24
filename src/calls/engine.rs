//! Ход одного звонка: кто что шлёт Telegram и когда включается звук.
//!
//! Порядок (https://core.telegram.org/api/end-to-end/video-calls):
//! звонящий — requestCall(g_a_hash) → ждёт phoneCallAccepted(g_b) → confirmCall(g_a);
//! отвечающий — receivedCall → acceptCall(g_b) → ждёт phoneCall(g_a).
//! Дальше ntgcalls соединяется сама, а мы только носим её сигнальные пакеты туда и обратно.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ntgcalls as ntg;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinSet;
use tokio::time::{Instant, timeout};

use super::audio::{Audio, Far, Heard, RATE, Ringer, Source};
use super::{Request, Stage, View};
use crate::lang::tr;

/// Сколько звонит, пока не считаем, что не ответят. В проверках короче, чтобы не ждать.
const RING: Duration = Duration::from_secs(if cfg!(test) { 10 } else { 90 });
/// Сколько ждём ответа Telegram на один запрос.
const SERVER: Duration = Duration::from_secs(if cfg!(test) { 10 } else { 20 });
/// Такого перерыва между соседними секундами без сна компьютера не бывает.
const SLEPT: Duration = Duration::from_secs(20);
/// Сколько ждём ключей и соединения после ответа.
const CONNECT: Duration = Duration::from_secs(30);

/// Звонок на стороне Telegram.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Peer {
    pub id: i64,
    pub access_hash: i64,
}

#[derive(Clone, Debug)]
pub struct Dh {
    pub g: i32,
    pub p: Vec<u8>,
    pub random: Vec<u8>,
}

/// Сервер-посредник или STUN/TURN из ответа Telegram.
#[derive(Clone, Debug, Default)]
pub struct Endpoint {
    pub id: i64,
    pub ip: String,
    pub ipv6: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub turn: bool,
    pub stun: bool,
    pub tcp: bool,
    pub peer_tag: Option<Vec<u8>>,
}

/// Всё, что нужно для соединения, из `phoneCall`.
#[derive(Clone, Debug, Default)]
pub struct Agreed {
    pub g_a: Vec<u8>,
    pub fingerprint: i64,
    pub endpoints: Vec<Endpoint>,
    pub versions: Vec<String>,
    pub p2p: bool,
    pub custom: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    Hangup,
    Busy,
    Missed,
    Disconnect,
}

/// Что пришло от Telegram.
#[derive(Debug)]
pub enum Update {
    Requested { peer: Peer, user: i64, g_a_hash: Vec<u8>, video: bool, date: i64 },
    /// У собеседника звонит.
    Ringing { id: i64 },
    Accepted { id: i64, g_b: Vec<u8> },
    Established { id: i64, agreed: Agreed },
    Discarded { id: i64, why: Why },
    Signaling { id: i64, data: Vec<u8> },
}

/// Запросы к Telegram. `versions` — версии протокола, которые умеет ntgcalls.
pub trait Server: Send + Sync + 'static {
    fn dh(&self) -> impl Future<Output = anyhow::Result<Dh>> + Send;
    fn request(&self, user: i64, g_a_hash: Vec<u8>, versions: Vec<String>) -> impl Future<Output = anyhow::Result<Peer>> + Send;
    fn received(&self, peer: Peer) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn accept(&self, peer: Peer, g_b: Vec<u8>, versions: Vec<String>) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn confirm(&self, peer: Peer, g_a: Vec<u8>, fingerprint: i64, versions: Vec<String>) -> impl Future<Output = anyhow::Result<Agreed>> + Send;
    fn signal(&self, peer: Peer, data: Vec<u8>) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn discard(&self, peer: Peer, seconds: u32, why: Why) -> impl Future<Output = anyhow::Result<()>> + Send;
}

pub enum Input {
    Request(Request),
    Update(Update),
    /// Компьютер проснулся после сна. Само ядро замечает это по своим часам.
    #[cfg_attr(not(test), allow(dead_code))]
    Woke,
    /// Программа закрывается: положить трубку и ответить.
    Shutdown(std::sync::mpsc::Sender<()>),
}

pub enum Sound {
    Devices,
    /// Без устройств и гудков, для проверок.
    #[allow(dead_code)]
    Synthetic(Arc<Heard>),
}

/// Что сообщают библиотека и звук. `call` отсекает опоздавшее от прошлого звонка.
enum Native {
    Signal { call: u64, data: Vec<u8> },
    Link { call: u64, state: ntg::ConnectionState },
    Mic { call: u64, pcm: Vec<u8> },
    /// `None` — со звуком снова всё в порядке.
    Trouble { call: u64, text: Option<String> },
}

enum Step {
    /// Звоним и ждём ответа.
    Waiting,
    /// Нам звонят, трубку ещё не сняли.
    Offered { g_a_hash: Vec<u8> },
    /// Сняли, ждём ключ звонящего.
    Answered,
    /// Библиотека соединяется или уже соединилась.
    Media,
}

struct Call {
    view: View,
    peer: Peer,
    step: Step,
    link: Option<ntg::NTgCalls>,
    /// Сигнальные пакеты, пришедшие раньше, чем библиотека готова их принять.
    early: Vec<Vec<u8>>,
    far: Arc<Mutex<Far>>,
    muted: Arc<AtomicBool>,
    audio: Option<Audio>,
    ringer: Option<Ringer>,
    deadline: Option<Instant>,
}

struct Engine<S, E> {
    server: Arc<S>,
    sound: Sound,
    emit: E,
    native: mpsc::UnboundedSender<Native>,
    /// Очередь на отправку сигнальных пакетов: порядок важен, а ждать сервер тут нельзя.
    signals: mpsc::UnboundedSender<(Peer, Vec<u8>)>,
    call: Option<Call>,
    calls: u64,
    /// Растёт, когда человек кладёт трубку: ждать ответа Telegram после этого незачем.
    stop: watch::Receiver<u64>,
    /// Ещё не дошедшие до Telegram «трубку положили».
    discards: JoinSet<()>,
}

/// Ожидание прервано: человек положил трубку.
#[derive(Debug)]
struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cancelled")
    }
}

impl std::error::Error for Cancelled {}

fn no_answer_from_server() -> anyhow::Error {
    anyhow::anyhow!(tr("нет связи с Telegram", "no connection to Telegram"))
}

/// Ждёт ответа Telegram, но не дольше `SERVER` и только пока не положили трубку.
async fn ask<T>(stop: &mut watch::Receiver<u64>, request: impl Future<Output = anyhow::Result<T>>) -> anyhow::Result<T> {
    tokio::select! {
        answer = timeout(SERVER, request) => answer.map_err(|_| no_answer_from_server())?,
        Ok(()) = stop.changed() => Err(Cancelled.into()),
    }
}

/// Сообщает Telegram, что звонок кончен. Без связи повторяет, пока она не вернётся.
async fn tell_discard<S: Server>(server: Arc<S>, peer: Peer, seconds: u32, why: Why) {
    for attempt in 0..10u32 {
        match timeout(SERVER, server.discard(peer, seconds, why)).await {
            Ok(Ok(())) => return,
            // Telegram уже считает его конченным.
            Ok(Err(e)) if e.to_string().contains("CALL_ALREADY") || e.to_string().contains("CALL_PEER_INVALID") => return,
            _ => tokio::time::sleep(Duration::from_secs(1 << attempt.min(4))).await,
        }
    }
}

fn versions() -> anyhow::Result<Vec<String>> {
    Ok(ntg::NTgCalls::get_protocol()?.library_versions)
}

fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn external() -> ntg::MediaDescription {
    ntg::MediaDescription {
        microphone: Some(ntg::AudioDescription {
            media_source: ntg::MediaSource::External,
            sample_rate: RATE,
            channel_count: 1,
            input: String::new(),
            keep_open: true,
            bitrate: None,
            // Без этого ntgcalls ждёт и отдаёт пакеты Opus вместо PCM.
            format: Some(ntg::Format::Pcm),
            max_delay_ms: None,
        }),
        speaker: None,
        camera: None,
        screen: None,
    }
}

/// Ведёт звонки, пока открыт канал `inputs`. Нужен свой поток: объекты ntgcalls не `Sync`.
pub async fn run<S: Server>(server: Arc<S>, sound: Sound, mut outside: mpsc::UnboundedReceiver<Input>, emit: impl Fn(View)) {
    // Ядро может ждать Telegram, а «положить трубку» надо услышать и тогда.
    let (queued, mut inputs) = mpsc::unbounded_channel();
    let (hangups, stop) = watch::channel(0u64);
    tokio::spawn(async move {
        while let Some(input) = outside.recv().await {
            if matches!(input, Input::Request(Request::Hangup) | Input::Shutdown(_)) {
                hangups.send_modify(|n| *n += 1);
            }
            if queued.send(input).is_err() {
                break;
            }
        }
    });
    // Секундные отметки: большой пропуск между ними значит, что компьютер спал.
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut seen = std::time::Instant::now();
    let (native, mut from_native) = mpsc::unbounded_channel();
    let (signals, mut queue) = mpsc::unbounded_channel::<(Peer, Vec<u8>)>();
    let sender = server.clone();
    tokio::spawn(async move {
        while let Some((peer, data)) = queue.recv().await {
            // Потерянный пакет библиотека пошлёт снова.
            let _ = timeout(SERVER, sender.signal(peer, data)).await;
        }
    });
    let mut engine = Engine { server, sound, emit, native, signals, call: None, calls: 0, stop, discards: JoinSet::new() };
    loop {
        let deadline = engine.call.as_ref().and_then(|c| c.deadline);
        tokio::select! {
            input = inputs.recv() => {
                engine.stop.borrow_and_update();
                match input {
                    Some(Input::Request(r)) => engine.request(r).await,
                    Some(Input::Update(u)) => engine.update(u).await,
                    Some(Input::Woke) => engine.woke().await,
                    Some(Input::Shutdown(done)) => {
                        engine.close().await;
                        let _ = done.send(());
                        return;
                    }
                    None => {
                        engine.close().await;
                        return;
                    }
                }
            }
            _ = tick.tick() => {
                let now = std::time::Instant::now();
                if now.duration_since(seen) > SLEPT {
                    engine.woke().await;
                }
                seen = now;
                while engine.discards.try_join_next().is_some() {}
            }
            Some(event) = from_native.recv() => engine.native(event).await,
            _ = tokio::time::sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => engine.expired().await,
        }
    }
}

impl<S: Server, E: Fn(View)> Engine<S, E> {
    fn show(&self) {
        if let Some(c) = &self.call {
            (self.emit)(c.view.clone());
        }
    }

    fn ringer(&self, incoming: bool) -> Option<Ringer> {
        matches!(self.sound, Sound::Devices).then(|| Ringer::start(incoming, crate::settings::call_speaker()))
    }

    fn new_call(&mut self, user: i64, outgoing: bool, video: bool, peer: Peer, step: Step, stage: Stage) -> Call {
        self.calls += 1;
        Call {
            view: View { call: self.calls, user, outgoing, video, stage, emojis: String::new(), muted: false, since: None, trouble: None, other: None },
            peer,
            step,
            link: None,
            early: Vec::new(),
            far: Default::default(),
            muted: Default::default(),
            audio: None,
            ringer: None,
            deadline: Some(Instant::now() + RING),
        }
    }

    /// Создаёт объект библиотеки и подписывается на всё, что он сообщает.
    async fn open_link(&self, call: u64, user: i64, far: Arc<Mutex<Far>>) -> anyhow::Result<ntg::NTgCalls> {
        let mut link = ntg::NTgCalls::new();
        let to = self.native.clone();
        link.on_signaling_data(move |_, data| {
            let _ = to.send(Native::Signal { call, data });
        });
        let to = self.native.clone();
        link.on_connection_change(move |_, info| {
            let _ = to.send(Native::Link { call, state: info.state });
        });
        link.on_frames(move |_, mode, device, frames| {
            if mode == ntg::StreamMode::Playback && device == ntg::StreamDevice::Microphone {
                let mut far = far.lock().unwrap_or_else(|e| e.into_inner());
                for f in frames {
                    far.push(&f.data);
                }
            }
        });
        link.create_p2p_call(user).await?;
        Ok(link)
    }

    async fn request(&mut self, r: Request) {
        match r {
            Request::Start { user } => {
                if self.call.is_none() {
                    if let Err(e) = self.start(user).await {
                        self.fail(e).await;
                    }
                }
            }
            Request::Accept => {
                if let Err(e) = self.accept().await {
                    self.fail(e).await;
                }
            }
            Request::Hangup => self.hangup().await,
            Request::Mute(on) => {
                let Some(c) = &mut self.call else { return };
                c.muted.store(on, Ordering::Relaxed);
                c.view.muted = on;
                // Чтобы собеседник видел значок выключенного микрофона.
                if let (Some(link), Step::Media) = (&c.link, &c.step) {
                    let _ = if on { link.mute(c.view.user).await } else { link.unmute(c.view.user).await };
                }
                self.show();
            }
            Request::Devices => {
                if self.call.as_ref().is_some_and(|c| c.audio.is_some()) {
                    if let Some(c) = &mut self.call {
                        c.audio = None;
                        c.view.trouble = None;
                    }
                    self.start_audio();
                    self.show();
                }
            }
        }
    }

    async fn start(&mut self, user: i64) -> anyhow::Result<()> {
        // Номер звонка у Telegram пока неизвестен: запрос ещё не отправлен.
        let unknown = Peer { id: 0, access_hash: 0 };
        let mut call = self.new_call(user, true, false, unknown, Step::Waiting, Stage::Calling);
        (self.emit)(call.view.clone());
        let prepared = async {
            let link = self.open_link(call.view.call, user, call.far.clone()).await?;
            let dh = ask(&mut self.stop, self.server.dh()).await?;
            let dh = ntg::DhConfig { g: dh.g, p: dh.p, random: dh.random };
            let g_a_hash = link.init_exchange(user, &dh, None).await?;
            let peer = self.request_call(user, g_a_hash).await?;
            anyhow::Ok((link, peer))
        }
        .await;
        let (link, peer) = match prepared {
            Ok(x) => x,
            Err(e) => {
                call.view.stage = Stage::Ended(if e.is::<Cancelled>() { tr("Звонок отменён", "Call cancelled").into() } else { explain(&e) });
                (self.emit)(call.view);
                return Ok(());
            }
        };
        call.peer = peer;
        call.link = Some(link);
        call.ringer = self.ringer(false);
        call.deadline = Some(Instant::now() + RING);
        self.call = Some(call);
        Ok(())
    }

    /// `phone.requestCall`. Запрос не бросаем на полпути: у собеседника уже может звонить,
    /// и если ждать перестали, опоздавший ответ сразу отменяет такой звонок.
    async fn request_call(&mut self, user: i64, g_a_hash: Vec<u8>) -> anyhow::Result<Peer> {
        let server = self.server.clone();
        let versions = versions()?;
        let (answer, wait) = oneshot::channel();
        self.discards.spawn(async move {
            let result = server.request(user, g_a_hash, versions).await;
            if let Err(Ok(peer)) = answer.send(result) {
                tell_discard(server, peer, 0, Why::Missed).await;
            }
        });
        ask(&mut self.stop, async { wait.await? }).await
    }

    async fn accept(&mut self) -> anyhow::Result<()> {
        let Some(c) = &mut self.call else { return Ok(()) };
        let Step::Offered { g_a_hash } = &c.step else { return Ok(()) };
        let g_a_hash = g_a_hash.clone();
        c.ringer = None;
        c.view.stage = Stage::Connecting;
        c.deadline = Some(Instant::now() + CONNECT);
        let (call, user, peer, far) = (c.view.call, c.view.user, c.peer, c.far.clone());
        self.show();
        let link = self.open_link(call, user, far).await?;
        let dh = ask(&mut self.stop, self.server.dh()).await?;
        let dh = ntg::DhConfig { g: dh.g, p: dh.p, random: dh.random };
        let g_b = link.init_exchange(user, &dh, Some(&g_a_hash)).await?;
        ask(&mut self.stop, self.server.accept(peer, g_b, versions()?)).await?;
        if let Some(c) = &mut self.call {
            c.link = Some(link);
            c.step = Step::Answered;
        }
        Ok(())
    }

    async fn connect(&mut self, agreed: Agreed) -> anyhow::Result<()> {
        let Some(c) = &mut self.call else { return Ok(()) };
        let Some(link) = &c.link else { return Ok(()) };
        let user = c.view.user;
        c.step = Step::Media;
        c.ringer = None;
        c.view.emojis = link.get_emojis_fingerprint(user).await?;
        c.view.stage = Stage::Connecting;
        c.deadline = Some(Instant::now() + CONNECT);
        link.set_stream_sources(user, ntg::StreamMode::Capture, &external()).await?;
        link.set_stream_sources(user, ntg::StreamMode::Playback, &external()).await?;
        let servers: Vec<ntg::RTCServer> = agreed
            .endpoints
            .into_iter()
            .map(|e| ntg::RTCServer {
                id: e.id as u64,
                ipv4: e.ip,
                ipv6: e.ipv6,
                port: e.port,
                username: e.username,
                password: e.password,
                turn: e.turn,
                stun: e.stun,
                tcp: e.tcp,
                peer_tag: e.peer_tag,
            })
            .collect();
        link.connect_p2p(user, &servers, &agreed.versions, agreed.p2p, agreed.custom.as_deref()).await?;
        for data in std::mem::take(&mut c.early) {
            link.send_signaling_data(user, &data).await?;
        }
        self.show();
        Ok(())
    }

    /// Звонок, к которому относится обновление с этим номером.
    fn current(&mut self, id: i64) -> Option<&mut Call> {
        self.call.as_mut().filter(|c| c.peer.id == id)
    }

    async fn update(&mut self, u: Update) {
        match u {
            Update::Requested { peer, user, g_a_hash, video, date } => {
                // Старые звонки приходят повторно при догрузке пропущенных обновлений.
                if now_unix() - date > RING.as_secs() as i64 * 2 {
                    return;
                }
                match &self.call {
                    Some(c) if c.peer.id == peer.id => {}
                    Some(_) => {
                        self.discards.spawn(tell_discard(self.server.clone(), peer, 0, Why::Busy));
                        // Об отбитом звонке надо сказать: иначе о нём не узнать.
                        if let Some(c) = &mut self.call {
                            c.view.other = Some(user);
                        }
                        self.show();
                    }
                    None => {
                        let mut call = self.new_call(user, false, video, peer, Step::Offered { g_a_hash }, Stage::Incoming);
                        call.ringer = self.ringer(true);
                        self.call = Some(call);
                        self.show();
                        let _ = ask(&mut self.stop, self.server.received(peer)).await;
                    }
                }
            }
            Update::Ringing { id } => {
                if let Some(c) = self.current(id).filter(|c| c.view.stage == Stage::Calling) {
                    c.view.stage = Stage::Ringing;
                    self.show();
                }
            }
            Update::Accepted { id, g_b } => {
                let Some(c) = self.current(id) else { return };
                if !c.view.outgoing {
                    self.end(tr("Ответили на другом устройстве", "Answered on another device").into());
                    return;
                }
                if !matches!(c.step, Step::Waiting) {
                    return;
                }
                let (user, peer) = (c.view.user, c.peer);
                c.ringer = None;
                c.view.stage = Stage::Connecting;
                c.deadline = Some(Instant::now() + CONNECT);
                self.show();
                if let Err(e) = self.confirm(user, peer, g_b).await {
                    self.fail(e).await;
                }
            }
            Update::Established { id, agreed } => {
                let Some(c) = self.current(id) else { return };
                match c.step {
                    Step::Answered => {
                        let user = c.view.user;
                        let result = async {
                            if let Some(link) = self.call.as_ref().and_then(|c| c.link.as_ref()) {
                                link.exchange_keys(user, &agreed.g_a, agreed.fingerprint).await?;
                            }
                            self.connect(agreed).await
                        }
                        .await;
                        if let Err(e) = result {
                            self.fail(e).await;
                        }
                    }
                    Step::Offered { .. } => self.end(tr("Ответили на другом устройстве", "Answered on another device").into()),
                    // Свой звонок: то же самое уже пришло ответом на confirmCall.
                    Step::Waiting | Step::Media => {}
                }
            }
            Update::Discarded { id, why } => {
                let Some(c) = self.current(id) else { return };
                let (outgoing, talked) = (c.view.outgoing, c.view.since.is_some());
                let text = match why {
                    Why::Busy if outgoing && !talked => tr("Занято или отклонили", "Busy or declined"),
                    Why::Missed if outgoing => tr("Нет ответа", "No answer"),
                    Why::Missed => tr("Пропущенный звонок", "Missed call"),
                    Why::Hangup if outgoing && !talked => tr("Собеседник отклонил звонок", "The call was declined"),
                    Why::Disconnect => tr("Соединение оборвалось", "The connection was lost"),
                    Why::Hangup | Why::Busy => tr("Звонок завершён", "Call ended"),
                };
                self.end(text.into());
            }
            Update::Signaling { id, data } => {
                let Some(c) = self.current(id) else { return };
                match (&c.link, &c.step) {
                    (Some(link), Step::Media) => {
                        let _ = link.send_signaling_data(c.view.user, &data).await;
                    }
                    _ if c.early.len() < 200 => c.early.push(data),
                    _ => {}
                }
            }
        }
    }

    async fn confirm(&mut self, user: i64, peer: Peer, g_b: Vec<u8>) -> anyhow::Result<()> {
        let Some(link) = self.call.as_ref().and_then(|c| c.link.as_ref()) else { return Ok(()) };
        let auth = link.exchange_keys(user, &g_b, 0).await?;
        let agreed = ask(&mut self.stop, self.server.confirm(peer, auth.g_a_or_b, auth.key_fingerprint, versions()?)).await?;
        self.connect(agreed).await
    }

    async fn native(&mut self, event: Native) {
        let number = match &event {
            Native::Signal { call, .. } | Native::Link { call, .. } | Native::Mic { call, .. } | Native::Trouble { call, .. } => *call,
        };
        let Some(c) = self.call.as_mut().filter(|c| c.view.call == number) else { return };
        match event {
            Native::Signal { data, .. } => {
                let _ = self.signals.send((c.peer, data));
            }
            Native::Mic { pcm, .. } => {
                if let Some(link) = &c.link {
                    let info = ntg::FrameData {
                        absolute_capture_timestamp_ms: 0,
                        rotation: ntg::VideoRotation::VideoRotation0,
                        width: 0,
                        height: 0,
                        codec: ntg::Codec::Pcm,
                        keyframe: false,
                    };
                    let _ = link.send_external_frame(c.view.user, ntg::StreamDevice::Microphone, &pcm, &info).await;
                }
            }
            Native::Trouble { text, .. } => {
                c.view.trouble = text;
                self.show();
            }
            Native::Link { state, .. } => match state {
                ntg::ConnectionState::Connected => {
                    if c.view.since.is_none() {
                        c.view.since = Some(std::time::Instant::now());
                    }
                    c.view.stage = Stage::Active;
                    c.deadline = None;
                    if c.audio.is_none() {
                        self.start_audio();
                    }
                    self.show();
                }
                ntg::ConnectionState::Connecting => {
                    if c.view.stage == Stage::Active {
                        c.view.stage = Stage::Connecting;
                        c.deadline = Some(Instant::now() + CONNECT);
                        self.show();
                    }
                }
                ntg::ConnectionState::Failed | ntg::ConnectionState::Timeout | ntg::ConnectionState::Closed => {
                    self.drop_call(tr("Соединение оборвалось", "The connection was lost").into(), Why::Disconnect).await;
                }
            },
        }
    }

    fn start_audio(&mut self) {
        let Some(c) = &mut self.call else { return };
        let source = match &self.sound {
            Sound::Devices => Source::Devices { mic: crate::settings::call_mic(), speaker: crate::settings::call_speaker() },
            Sound::Synthetic(heard) => Source::Synthetic(heard.clone()),
        };
        let call = c.view.call;
        let (mic, trouble) = (self.native.clone(), self.native.clone());
        c.audio = Some(Audio::start(
            source,
            c.far.clone(),
            c.muted.clone(),
            move |pcm| {
                let _ = mic.send(Native::Mic { call, pcm });
            },
            move |text| {
                let _ = trouble.send(Native::Trouble { call, text });
            },
        ));
    }

    async fn expired(&mut self) {
        let Some(c) = &self.call else { return };
        match c.step {
            Step::Waiting => self.drop_call(tr("Нет ответа", "No answer").into(), Why::Missed).await,
            // Звонящий обычно отменяет сам, но мог и пропасть.
            Step::Offered { .. } => self.drop_call(tr("Пропущенный звонок", "Missed call").into(), Why::Missed).await,
            _ => self.drop_call(tr("Не удалось соединиться", "Could not connect").into(), Why::Disconnect).await,
        }
    }

    /// Убирает звонок у себя и показывает, чем он кончился. Telegram не трогает.
    fn end(&mut self, text: String) {
        let Some(mut c) = self.call.take() else { return };
        c.audio = None;
        c.ringer = None;
        c.view.stage = Stage::Ended(text);
        (self.emit)(c.view);
        // `link` уничтожается здесь же вместе с `c`.
    }

    /// То же и сообщает Telegram, что трубку положили.
    async fn drop_call(&mut self, text: String, why: Why) {
        let Some(c) = &self.call else { return };
        let (peer, seconds) = (c.peer, c.view.since.map_or(0, |s| s.elapsed().as_secs() as u32));
        self.end(text);
        if peer.id != 0 {
            // Не ждём: без связи запрос уйдёт позже, а окно и микрофон уже свободны.
            self.discards.spawn(tell_discard(self.server.clone(), peer, seconds, why));
        }
    }

    /// После сна соединения уже нет, а собеседник давно не слышит.
    async fn woke(&mut self) {
        if self.call.is_some() {
            self.drop_call(tr("Компьютер засыпал, звонок прерван", "The computer went to sleep, the call ended").into(), Why::Disconnect).await;
        }
    }

    /// Перед выходом: положить трубку и дать этому дойти до Telegram.
    async fn close(&mut self) {
        self.hangup().await;
        let _ = timeout(Duration::from_millis(2500), async { while self.discards.join_next().await.is_some() {} }).await;
    }

    async fn hangup(&mut self) {
        let Some(c) = &self.call else { return };
        let (text, why) = match (&c.step, c.view.since) {
            (_, Some(_)) => (tr("Звонок завершён", "Call ended"), Why::Hangup),
            (Step::Offered { .. }, None) => (tr("Звонок отклонён", "Call declined"), Why::Busy),
            (_, None) if c.view.outgoing => (tr("Звонок отменён", "Call cancelled"), Why::Missed),
            (_, None) => (tr("Звонок завершён", "Call ended"), Why::Hangup),
        };
        self.drop_call(text.into(), why).await;
    }

    async fn fail(&mut self, e: anyhow::Error) {
        // Трубку положили сами: это разберёт уже стоящая в очереди просьба.
        if e.is::<Cancelled>() {
            return;
        }
        self.drop_call(explain(&e), Why::Disconnect).await;
    }
}

/// Ошибки Telegram, которые стоит объяснить по-человечески.
fn explain(e: &anyhow::Error) -> String {
    let text = e.to_string();
    let known = [
        ("USER_PRIVACY_RESTRICTED", tr("Настройки приватности собеседника не разрешают ему звонить", "Their privacy settings do not allow calling them")),
        ("USER_IS_BLOCKED", tr("Вы в чёрном списке у собеседника", "They have blocked you")),
        ("YOU_BLOCKED_USER", tr("Сначала разблокируйте собеседника", "Unblock them first")),
        ("PARTICIPANT_VERSION_OUTDATED", tr("У собеседника слишком старая версия Telegram", "Their Telegram version is too old")),
        ("CALL_PROTOCOL", tr("Версии звонков не совместимы", "The call versions are not compatible")),
        ("CALL_ALREADY_", tr("Звонок уже кончился", "The call is already over")),
        ("FLOOD_WAIT", tr("Слишком много звонков подряд, подождите", "Too many calls in a row, wait a little")),
    ];
    known
        .iter()
        .find(|(code, _)| text.contains(code))
        .map_or_else(|| tf!("Звонок не получился: {text}", "The call failed: {text}"), |(_, human)| (*human).to_string())
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
