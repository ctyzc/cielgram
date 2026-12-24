//! Голосовые звонки один на один.
//!
//! Протокол Telegram (запрос, ключи, сигнальные пакеты) ведёт `engine`, шифрование и сеть —
//! библиотека ntgcalls, звук — `audio`. Про grammers и GPUI эти модули не знают.

pub mod audio;
pub mod engine;
mod nocodec;

/// Что окно просит сделать.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Позвонить человеку.
    Start { user: i64 },
    /// Ответить на входящий.
    Accept,
    /// Положить трубку, отклонить или отменить.
    Hangup,
    Mute(bool),
    /// Выбрали другой микрофон или динамики.
    Devices,
}

/// На каком шаге звонок.
#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    /// Запрос отправлен, у собеседника ещё не звонит.
    Calling,
    /// У собеседника звонит.
    Ringing,
    /// Звонят нам.
    Incoming,
    /// Ключи согласованы, устанавливается соединение.
    Connecting,
    Active,
    /// Кончился; внутри объяснение для человека.
    Ended(String),
}

/// Всё, что окну нужно знать о звонке. Присылается целиком при каждом изменении.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    /// Номер звонка внутри этого запуска.
    pub call: u64,
    pub user: i64,
    pub outgoing: bool,
    /// Собеседник звонит по видео: мы отвечаем только звуком.
    pub video: bool,
    pub stage: Stage,
    /// Четыре эмодзи для сверки ключа голосом.
    pub emojis: String,
    pub muted: bool,
    /// Когда соединились.
    pub since: Option<std::time::Instant>,
    /// Что не так со звуком, пока разговор идёт.
    pub trouble: Option<String>,
    /// Кто звонил во время этого разговора и получил «занято».
    pub other: Option<i64>,
}
