//! Вход по QR-коду: код показывается в окне, его сканируют телефоном, где вход уже выполнен.
//!
//! Токен входа равносилен паролю, поэтому он не пишется ни в лог, ни в текст ошибок.

use crate::lang::tr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use grammers_client::{Client, SignInError, client::PasswordToken, tl};
use grammers_mtsender::{InvocationError, SenderPoolFatHandle};
use grammers_session::{
    Session,
    storages::SqliteSession,
    types::{PeerAuth, PeerInfo, UpdateState, UpdatesState},
    updates::UpdatesLike,
};
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::Tx;
use crate::model::{Cmd, Event, Phase, QrMatrix};

/// Всё, что нужно для входа по коду помимо самого клиента.
pub(super) struct QrLogin<'a> {
    pub client: &'a Client,
    pub handle: &'a SenderPoolFatHandle,
    pub session: &'a SqliteSession,
    pub api_id: i32,
    pub api_hash: &'a str,
    pub cmds: &'a mut mpsc::UnboundedReceiver<Cmd>,
    pub updates: &'a mut mpsc::Receiver<UpdatesLike>,
    pub tx: &'a Tx,
}

#[derive(PartialEq)]
pub(super) enum Outcome {
    SignedIn,
    /// Пользователь вернулся ко входу по номеру.
    Back,
}

/// Чем кончился один запрос токена.
enum Step {
    Show { token: Vec<u8>, expires: i32 },
    Done,
    /// Включён облачный пароль.
    Password,
}

impl QrLogin<'_> {
    pub(super) async fn run(&mut self) -> anyhow::Result<Outcome> {
        let _ = self.tx.send(Event::Phase(Phase::NeedQr(QrMatrix::default()))).await;
        let mut pause = Duration::from_secs(5);
        loop {
            let wait = match self.step().await {
                Ok(Step::Done) => return Ok(Outcome::SignedIn),
                Ok(Step::Password) => return self.password().await,
                Ok(Step::Show { token, expires }) => {
                    pause = Duration::from_secs(5);
                    match matrix(&token) {
                        Some(code) => {
                            let _ = self.tx.send(Event::Phase(Phase::NeedQr(code))).await;
                        }
                        None => {
                            let _ = self.tx.send(Event::Error(tr("Не удалось нарисовать код", "Could not draw the code").into())).await;
                        }
                    }
                    lifetime(expires, unix_now())
                }
                Err(e) => {
                    let wait = flood_wait(&e).unwrap_or(pause);
                    let _ = self.tx.send(Event::Error(format!("{e}"))).await;
                    pause = (pause * 2).min(Duration::from_secs(60));
                    wait
                }
            };
            // Ждём: телефон принял код, код устарел или пользователь передумал.
            let deadline = Instant::now() + wait;
            loop {
                tokio::select! {
                    _ = tokio::time::sleep_until(deadline) => break,
                    update = self.updates.recv() => match update {
                        Some(u) if is_login_token(&u) => break,
                        Some(_) => {}
                        None => anyhow::bail!(tr("соединение закрыто", "connection closed")),
                    },
                    cmd = self.cmds.recv() => match cmd {
                        None => anyhow::bail!(tr("окно закрыто", "the window is closed")),
                        Some(Cmd::QrCancel) => return Ok(Outcome::Back),
                        Some(_) => {}
                    },
                }
            }
        }
    }

    /// Просит токен. После сканирования тот же запрос отвечает «принято».
    async fn step(&self) -> Result<Step, InvocationError> {
        let request = tl::functions::auth::ExportLoginToken {
            api_id: self.api_id,
            api_hash: self.api_hash.to_string(),
            except_ids: Vec::new(),
        };
        let answer = match self.client.invoke(&request).await {
            Ok(tl::enums::auth::LoginToken::MigrateTo(m)) => self.migrate(m.dc_id, m.token).await,
            other => other,
        };
        match answer {
            Ok(tl::enums::auth::LoginToken::Token(t)) => Ok(Step::Show { token: t.token, expires: t.expires }),
            Ok(tl::enums::auth::LoginToken::Success(s)) => {
                self.finish(s.authorization).await?;
                Ok(Step::Done)
            }
            // Второй переезд подряд: попробуем заново чуть позже.
            Ok(tl::enums::auth::LoginToken::MigrateTo(_)) => Ok(Step::Show { token: Vec::new(), expires: 0 }),
            Err(e) if e.is("SESSION_PASSWORD_NEEDED") => Ok(Step::Password),
            Err(e) => Err(e),
        }
    }

    /// Аккаунт живёт в другом дата-центре: переезжаем туда и отдаём токен там.
    async fn migrate(&self, dc: i32, token: Vec<u8>) -> Result<tl::enums::auth::LoginToken, InvocationError> {
        let old = self.session.home_dc_id().map_err(session_error)?;
        self.handle.disconnect_from_dc(old);
        self.session.set_home_dc_id(dc).await.map_err(session_error)?;
        self.client.invoke(&tl::functions::auth::ImportLoginToken { token }).await
    }

    /// То же, что библиотека делает после входа по коду: запоминает себя и начальную точку обновлений.
    async fn finish(&self, authorization: tl::enums::auth::Authorization) -> Result<(), InvocationError> {
        let tl::enums::auth::Authorization::Authorization(a) = authorization else {
            return Err(InvocationError::Io(std::io::Error::other(tr("аккаунт не зарегистрирован", "this number is not registered"))));
        };
        let state = self.client.invoke(&tl::functions::updates::GetState {}).await.ok();
        if let tl::enums::User::User(u) = a.user {
            self.session
                .cache_peer(PeerInfo::User {
                    id: u.id,
                    auth: u.access_hash.map(PeerAuth::from_hash),
                    bot: Some(u.bot),
                    is_self: Some(true),
                })
                .await
                .map_err(session_error)?;
        }
        if let Some(tl::enums::updates::State::State(s)) = state {
            self.session
                .set_update_state(UpdateState::All(UpdatesState {
                    pts: s.pts,
                    qts: s.qts,
                    date: s.date,
                    seq: s.seq,
                    channels: Vec::new(),
                }))
                .await
                .map_err(session_error)?;
        }
        Ok(())
    }

    /// Свежие параметры проверки пароля; `None`, если получить их не вышло (ошибка уже показана).
    async fn password_info(&self) -> Option<PasswordToken> {
        match self.client.invoke(&tl::functions::account::GetPassword {}).await {
            Ok(info) => Some(PasswordToken::new(info.into())),
            Err(e) => {
                let _ = self.tx.send(Event::Error(format!("{e}"))).await;
                None
            }
        }
    }

    /// Облачный пароль. Параметры проверки одноразовые, поэтому на каждую попытку берутся заново.
    async fn password(&mut self) -> anyhow::Result<Outcome> {
        let mut shown = false;
        loop {
            if !shown {
                let Some(token) = self.password_info().await else { return Ok(Outcome::Back) };
                let hint = token.hint().unwrap_or("").to_string();
                let _ = self.tx.send(Event::Phase(Phase::NeedPassword { hint })).await;
                shown = true;
            }
            let password = loop {
                match self.cmds.recv().await {
                    None => anyhow::bail!(tr("окно закрыто", "the window is closed")),
                    Some(Cmd::Password(p)) => break p,
                    Some(Cmd::QrCancel) => return Ok(Outcome::Back),
                    Some(_) => {}
                }
            };
            // Пока человек набирал пароль, параметры могли устареть: берём свежие.
            let Some(token) = self.password_info().await else { return Ok(Outcome::Back) };
            match self.client.check_password(token, password.trim()).await {
                Ok(_) => return Ok(Outcome::SignedIn),
                Err(SignInError::InvalidPassword(_)) => {
                    let _ = self.tx.send(Event::Error(tr("Неверный пароль", "Wrong password").into())).await;
                }
                Err(e) => {
                    let _ = self.tx.send(Event::Error(format!("{e}"))).await;
                }
            }
        }
    }
}

fn session_error(e: impl std::fmt::Display) -> InvocationError {
    InvocationError::Io(std::io::Error::other(e.to_string()))
}

/// Сколько Telegram велел подождать.
fn flood_wait(e: &InvocationError) -> Option<Duration> {
    match e {
        InvocationError::Rpc(r) if r.code == 420 => r.value.map(|s| Duration::from_secs(s.into())),
        _ => None,
    }
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Сколько ещё показывать код. Если часы компьютера сильно врут, берём обычный срок.
fn lifetime(expires: i32, now: i64) -> Duration {
    let left = i64::from(expires) - now;
    Duration::from_secs(if (1..=60).contains(&left) { left as u64 } else { 25 })
}

/// Телефон принял код.
fn is_login_token(update: &UpdatesLike) -> bool {
    let token = |u: &tl::enums::Update| matches!(u, tl::enums::Update::LoginToken);
    let UpdatesLike::Updates(updates) = update else { return false };
    match updates {
        tl::enums::Updates::UpdateShort(u) => token(&u.update),
        tl::enums::Updates::Updates(u) => u.updates.iter().any(token),
        tl::enums::Updates::Combined(u) => u.updates.iter().any(token),
        _ => false,
    }
}

/// Ссылка, которую понимает сканер в приложении Telegram.
fn link(token: &[u8]) -> String {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::from("tg://login?token=");
    for chunk in token.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        // Три байта дают четыре знака; хвост без знаков «=».
        for i in 0..=chunk.len() {
            out.push(char::from(ABC[(n >> (18 - 6 * i) & 63) as usize]));
        }
    }
    out
}

fn matrix(token: &[u8]) -> Option<QrMatrix> {
    if token.is_empty() {
        return None;
    }
    let code = qrcode::QrCode::new(link(token)).ok()?;
    let dark = code.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect();
    Some(QrMatrix { side: code.width(), dark })
}

/// Демо без аккаунта: кнопки ходят между номером телефона и кодом, сам код ненастоящий.
pub(super) async fn demo(cmds: &mut mpsc::UnboundedReceiver<Cmd>, tx: &Tx) {
    let mut next = Some(Cmd::Qr);
    while let Some(cmd) = next {
        let phase = match cmd {
            Cmd::Qr => matrix(b"demo, not a real login token 000").map(Phase::NeedQr),
            Cmd::QrCancel => Some(Phase::NeedPhone),
            _ => None,
        };
        if let Some(phase) = phase {
            let _ = tx.send(Event::Phase(phase)).await;
        }
        next = cmds.recv().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_is_base64url_without_padding() {
        assert_eq!(link(b"f"), "tg://login?token=Zg");
        assert_eq!(link(b"fo"), "tg://login?token=Zm8");
        assert_eq!(link(b"foobar"), "tg://login?token=Zm9vYmFy");
        assert_eq!(link(&[0xfb, 0xff]), "tg://login?token=-_8");
    }

    #[test]
    fn matrix_is_square_and_has_the_finder_corner() {
        let m = matrix(&[7; 32]).unwrap();
        assert_eq!(m.dark.len(), m.side * m.side);
        assert!(m.dark[..7].iter().all(|d| *d) && !m.dark[7]);
        assert_eq!(matrix(&[]), None);
    }

    #[test]
    fn the_token_does_not_get_into_debug_output() {
        let m = matrix(&[7; 32]).unwrap();
        let text = format!("{:?}", Phase::NeedQr(m));
        assert!(text.len() < 40, "{text}");
    }

    #[test]
    fn lifetime_survives_a_wrong_clock() {
        assert_eq!(lifetime(1030, 1000), Duration::from_secs(30));
        assert_eq!(lifetime(1030, 5000), Duration::from_secs(25));
        assert_eq!(lifetime(5000, 1000), Duration::from_secs(25));
    }

    #[test]
    fn only_the_login_token_update_counts() {
        let short = |update| {
            UpdatesLike::Updates(tl::enums::Updates::UpdateShort(tl::types::UpdateShort { update, date: 0 }))
        };
        assert!(is_login_token(&short(tl::enums::Update::LoginToken)));
        assert!(!is_login_token(&short(tl::enums::Update::Config)) );
        assert!(!is_login_token(&UpdatesLike::ConnectionClosed));
    }
}
