//! Звонки на стороне Telegram: запросы `phone.*`, разбор обновлений и поток ядра звонков.

use std::sync::Arc;
use std::time::Duration;

use grammers_client::{Client, tl};
use tokio::sync::mpsc;

use super::{Refs, Tx};
use crate::{
    calls::{
        Request, Stage, View,
        engine::{self, Agreed, Dh, Endpoint, Input, Peer, Server, Sound, Update, Why},
    },
    lang::tr,
    model::Event,
};

struct Telegram {
    client: Client,
    refs: Refs,
}

/// Что происходило со звонками, чтобы разобрать неудачный: шаги и ошибки,
/// без имён, адресов и ключей. Файл `calls.log` рядом с настройками.
fn log(line: &str) {
    use std::io::Write as _;
    let Some(path) = crate::settings::dir().map(|d| d.join("calls.log")) else { return };
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 64 * 1024) {
        let _ = std::fs::remove_file(&path);
    }
    let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{time} {line}");
    }
}

/// Пишет в журнал, чем кончился запрос, и отдаёт ответ дальше.
fn noted<T, E: std::fmt::Display>(what: &str, result: Result<T, E>) -> Result<T, E> {
    if let Err(e) = &result {
        log(&format!("{what}: {e}"));
    }
    result
}

/// Как предлагают соединяться, без самих адресов.
fn summary(a: &Agreed) -> String {
    let webrtc = a.endpoints.iter().filter(|e| e.username.is_some()).count();
    format!("versions {:?}, p2p {}, reflectors {}, webrtc servers {webrtc}", a.versions, a.p2p, a.endpoints.len() - webrtc)
}

fn input(peer: Peer) -> tl::enums::InputPhoneCall {
    tl::types::InputPhoneCall { id: peer.id, access_hash: peer.access_hash }.into()
}

/// Слои 65–92 — то, что называют все нынешние клиенты; выбор версии идёт по `library_versions`.
/// С прокси (`udp_p2p == false`) просим только серверы Telegram: собеседник не должен увидеть адрес.
fn protocol(library_versions: Vec<String>) -> tl::enums::PhoneCallProtocol {
    tl::types::PhoneCallProtocol { udp_p2p: !crate::settings::proxied(), udp_reflector: true, min_layer: 65, max_layer: 92, library_versions }.into()
}

fn endpoint(c: tl::enums::PhoneConnection) -> Endpoint {
    match c {
        tl::enums::PhoneConnection::Connection(c) => Endpoint {
            id: c.id,
            ip: c.ip,
            ipv6: c.ipv6,
            port: c.port as u16,
            tcp: c.tcp,
            peer_tag: Some(c.peer_tag),
            ..Default::default()
        },
        tl::enums::PhoneConnection::Webrtc(c) => Endpoint {
            id: c.id,
            ip: c.ip,
            ipv6: c.ipv6,
            port: c.port as u16,
            username: Some(c.username),
            password: Some(c.password),
            turn: c.turn,
            stun: c.stun,
            ..Default::default()
        },
    }
}

fn agreed(c: tl::types::PhoneCall) -> Agreed {
    let tl::enums::PhoneCallProtocol::Protocol(p) = c.protocol;
    Agreed {
        g_a: c.g_a_or_b,
        fingerprint: c.key_fingerprint,
        endpoints: c.connections.into_iter().map(endpoint).collect(),
        versions: p.library_versions,
        p2p: c.p2p_allowed && !crate::settings::proxied(),
        custom: c.custom_parameters.map(|d| {
            let tl::enums::DataJson::Json(j) = d;
            j.data
        }),
    }
}

impl Server for Telegram {
    async fn dh(&self) -> anyhow::Result<Dh> {
        match noted("getDhConfig", self.client.invoke(&tl::functions::messages::GetDhConfig { version: 0, random_length: 256 }).await)? {
            tl::enums::messages::DhConfig::Config(c) => Ok(Dh { g: c.g, p: c.p, random: c.random }),
            // Версию 0 мы не знаем, так что «не изменилось» прийти не должно.
            tl::enums::messages::DhConfig::NotModified(_) => anyhow::bail!("messages.getDhConfig: not modified"),
        }
    }

    async fn request(&self, user: i64, g_a_hash: Vec<u8>, versions: Vec<String>) -> anyhow::Result<Peer> {
        let peer = self.refs.lock().ok().and_then(|r| r.get(&user).copied());
        let peer = peer.ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
        let mut random = [0; 4];
        getrandom::fill(&mut random).map_err(|e| anyhow::anyhow!("{e}"))?;
        let call = tl::functions::phone::RequestCall {
            video: false,
            user_id: peer.into(),
            random_id: i32::from_le_bytes(random),
            g_a_hash,
            protocol: protocol(versions),
        };
        let tl::enums::phone::PhoneCall::Call(answer) = noted("requestCall", self.client.invoke(&call).await)?;
        match answer.phone_call {
            tl::enums::PhoneCall::Waiting(c) => Ok(Peer { id: c.id, access_hash: c.access_hash }),
            _ => anyhow::bail!("phone.requestCall: unexpected answer"),
        }
    }

    async fn received(&self, peer: Peer) -> anyhow::Result<()> {
        noted("receivedCall", self.client.invoke(&tl::functions::phone::ReceivedCall { peer: input(peer) }).await)?;
        Ok(())
    }

    async fn accept(&self, peer: Peer, g_b: Vec<u8>, versions: Vec<String>) -> anyhow::Result<()> {
        let call = tl::functions::phone::AcceptCall { peer: input(peer), g_b, protocol: protocol(versions) };
        noted("acceptCall", self.client.invoke(&call).await)?;
        Ok(())
    }

    async fn confirm(&self, peer: Peer, g_a: Vec<u8>, fingerprint: i64, versions: Vec<String>) -> anyhow::Result<Agreed> {
        let call = tl::functions::phone::ConfirmCall { peer: input(peer), g_a, key_fingerprint: fingerprint, protocol: protocol(versions) };
        let tl::enums::phone::PhoneCall::Call(answer) = noted("confirmCall", self.client.invoke(&call).await)?;
        match answer.phone_call {
            tl::enums::PhoneCall::Call(c) => {
                let agreed = agreed(c);
                log(&summary(&agreed));
                Ok(agreed)
            }
            _ => anyhow::bail!("phone.confirmCall: unexpected answer"),
        }
    }

    async fn signal(&self, peer: Peer, data: Vec<u8>) -> anyhow::Result<()> {
        noted("sendSignalingData", self.client.invoke(&tl::functions::phone::SendSignalingData { peer: input(peer), data }).await)?;
        Ok(())
    }

    async fn discard(&self, peer: Peer, seconds: u32, why: Why) -> anyhow::Result<()> {
        use tl::enums::PhoneCallDiscardReason as R;
        let reason = match why {
            Why::Hangup => R::Hangup,
            Why::Busy => R::Busy,
            Why::Missed => R::Missed,
            Why::Disconnect => R::Disconnect,
        };
        let call = tl::functions::phone::DiscardCall { video: false, peer: input(peer), duration: seconds as i32, reason, connection_id: 0 };
        noted("discardCall", self.client.invoke(&call).await)?;
        Ok(())
    }
}

/// Обновление Telegram, относящееся к звонкам.
pub(super) fn update(u: &tl::enums::Update) -> Option<Update> {
    use tl::enums::{PhoneCall as P, Update as U};
    Some(match u {
        U::PhoneCallSignalingData(x) => Update::Signaling { id: x.phone_call_id, data: x.data.clone() },
        U::PhoneCall(x) => match x.phone_call.clone() {
            P::Requested(c) => Update::Requested {
                peer: Peer { id: c.id, access_hash: c.access_hash },
                user: c.admin_id,
                g_a_hash: c.g_a_hash,
                video: c.video,
                date: i64::from(c.date),
            },
            P::Waiting(c) if c.receive_date.is_some() => Update::Ringing { id: c.id },
            P::Accepted(c) => Update::Accepted { id: c.id, g_b: c.g_b },
            P::Call(c) => {
                let agreed = agreed(c.clone());
                log(&summary(&agreed));
                Update::Established { id: c.id, agreed }
            }
            P::Discarded(c) => {
                use tl::enums::PhoneCallDiscardReason as R;
                let why = match c.reason {
                    Some(R::Busy) => Why::Busy,
                    Some(R::Missed) => Why::Missed,
                    Some(R::Disconnect) => Why::Disconnect,
                    _ => Why::Hangup,
                };
                Update::Discarded { id: c.id, why }
            }
            P::Waiting(_) | P::Empty(_) => return None,
        },
        _ => return None,
    })
}

/// Ядро звонков этого запуска: о выходе оно должно узнать из любого потока.
static ENGINE: std::sync::Mutex<Option<mpsc::UnboundedSender<Input>>> = std::sync::Mutex::new(None);

/// Перед выходом из программы: положить трубку и освободить микрофон. Ждёт недолго.
pub fn before_exit() {
    // Замок держится до конца ожидания. Выход идёт из двух мест сразу (поток Telegram и главный):
    // второй должен дождаться первого, иначе программа кончается, пока звонок ещё закрывается,
    // и падает внутри ntgcalls.
    let mut slot = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(engine) = slot.take() else { return };
    let (done, wait) = std::sync::mpsc::channel();
    if engine.send(Input::Shutdown(done)).is_ok() {
        // Обычно это мгновенно. Долго бывает на первом звонке, пока библиотека проверяет
        // кодировщики: выйти посреди этой проверки значит упасть. Окно к этому времени уже закрыто.
        let _ = wait.recv_timeout(Duration::from_secs(15));
    }
}

/// Связь с ядром звонков, которое живёт в своём потоке.
pub(super) struct Calls(mpsc::UnboundedSender<Input>);

impl Calls {
    pub(super) fn spawn(client: Client, tx: Tx, refs: Refs) -> Self {
        let (send, recv) = mpsc::unbounded_channel();
        let server = Arc::new(Telegram { client, refs });
        let started = std::thread::Builder::new().name("calls".into()).spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
            rt.block_on(engine::run(server, Sound::Devices, recv, move |view| {
                let way = if view.outgoing { "out" } else { "in" };
                log(&format!("{way} {:?} {}", view.stage, view.trouble.as_deref().unwrap_or_default()));
                let _ = tx.try_send(Event::Call(view));
            }));
        });
        if let Err(e) = started {
            eprintln!("calls: {e}");
        }
        if let Ok(mut engine) = ENGINE.lock() {
            *engine = Some(send.clone());
        }
        Self(send)
    }

    pub(super) fn request(&self, r: Request) {
        let _ = self.0.send(Input::Request(r));
    }

    pub(super) fn update(&self, u: Update) {
        let _ = self.0.send(Input::Update(u));
    }

    /// Перед выходом: положить трубку, но долго не ждать.
    pub(super) async fn shutdown(&self) {
        let _ = tokio::task::spawn_blocking(before_exit).await;
    }
}

#[cfg(test)]
mod exit_tests {
    // Не `*`: вместе с ним пришёл бы макрос `test` из gpui.
    use super::{ENGINE, Input, before_exit};
    use std::time::{Duration, Instant};

    #[test]
    fn a_second_exit_path_waits_for_the_first() {
        let (send, mut recv) = tokio::sync::mpsc::unbounded_channel();
        *ENGINE.lock().unwrap() = Some(send);
        let first = std::thread::spawn(before_exit);
        let Some(Input::Shutdown(done)) = recv.blocking_recv() else { panic!("no shutdown") };
        let started = Instant::now();
        let answer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            let _ = done.send(());
        });
        before_exit();
        assert!(started.elapsed() >= Duration::from_millis(200), "left while the call was closing");
        first.join().unwrap();
        answer.join().unwrap();
    }
}

/// Звонки демо-режима: ничего никуда не шлётся и устройства не открываются.
#[derive(Default)]
pub(super) struct Demo {
    view: Option<View>,
    calls: u64,
}

impl Demo {
    fn view(&mut self, user: i64, outgoing: bool, stage: Stage) -> View {
        self.calls += 1;
        View { call: self.calls, user, outgoing, video: false, stage, emojis: String::new(), muted: false, since: None, trouble: None, other: None }
    }

    async fn show(&self, tx: &Tx) {
        if let Some(v) = &self.view {
            let _ = tx.send(Event::Call(v.clone())).await;
        }
    }

    async fn connect(&mut self, tx: &Tx) {
        let Some(v) = &mut self.view else { return };
        v.stage = Stage::Active;
        v.emojis = "🐳🍀🎈🚲".into();
        v.since = Some(std::time::Instant::now());
        self.show(tx).await;
    }

    pub(super) async fn incoming(&mut self, tx: &Tx, user: i64) {
        self.view = Some(self.view(user, false, Stage::Incoming));
        self.show(tx).await;
    }

    pub(super) async fn run(&mut self, tx: &Tx, r: Request) {
        match r {
            Request::Start { user } => {
                self.view = Some(self.view(user, true, Stage::Ringing));
                self.show(tx).await;
                tokio::time::sleep(Duration::from_millis(1500)).await;
                self.connect(tx).await;
            }
            Request::Accept => self.connect(tx).await,
            Request::Mute(on) => {
                if let Some(v) = &mut self.view {
                    v.muted = on;
                }
                self.show(tx).await;
            }
            Request::Hangup => {
                if let Some(v) = &mut self.view {
                    v.stage = Stage::Ended(tr("Звонок завершён", "Call ended").into());
                }
                self.show(tx).await;
                self.view = None;
            }
            Request::Devices => {}
        }
    }
}
