//! Простые структуры, которые Telegram-часть отдаёт окну. Про grammers и GPUI они не знают.

use crate::lang::tr;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ChatKind {
    Contact,
    NonContact,
    Bot,
    Group,
    Channel,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Chat {
    pub id: i64,
    pub name: String,
    pub last_text: String,
    /// Unix-время последнего сообщения, секунды.
    pub last_date: i64,
    pub unread: i32,
    pub kind: ChatKind,
    /// Последнее своё сообщение, которое собеседник уже прочитал.
    #[serde(default)]
    pub read_outbox: i32,
    /// Последнее сообщение своё: в списке у него галочки.
    #[serde(default)]
    pub last_out: bool,
    /// Имя пользователя без `@`, если есть: по нему открывается чат из упоминания.
    #[serde(default)]
    pub username: String,
    /// Чат закреплён вверху списка.
    #[serde(default)]
    pub pinned: bool,
    /// Без звука: не уведомляем.
    #[serde(default)]
    pub muted: bool,
    /// Лежит в архиве.
    #[serde(default)]
    pub archived: bool,
    /// Помечен вручную как непрочитанный.
    #[serde(default)]
    pub unread_mark: bool,
    /// Группа с темами.
    #[serde(default)]
    pub forum: bool,
    /// Номер последнего сообщения, уже учтённого в этой записи.
    #[serde(default)]
    pub top: i32,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum SpanKind {
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
    Link(String),
    /// Упоминание: имя пользователя без `@` или числовой id (упоминание по имени).
    Mention(String),
    Hashtag,
    /// Команда боту вида `/help`.
    BotCommand,
    /// Кастомный эмодзи: номер его файла у Telegram. Сам участок — обычный эмодзи взамен.
    CustomEmoji(i64),
    /// Скрыто, пока не щёлкнут.
    Spoiler,
    Quote,
}

/// Участок текста сообщения с оформлением; границы — байты в `Msg::text`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Span {
    pub range: std::ops::Range<usize>,
    pub kind: SpanKind,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Reaction {
    pub emoji: String,
    pub count: i32,
    pub mine: bool,
}

/// Папка с чатами (фильтр диалогов Telegram).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Folder {
    pub id: i32,
    pub title: String,
    pub include: Vec<i64>,
    pub exclude: Vec<i64>,
    pub contacts: bool,
    pub non_contacts: bool,
    pub groups: bool,
    pub broadcasts: bool,
    pub bots: bool,
    pub exclude_read: bool,
    #[serde(default)]
    pub exclude_archived: bool,
    /// Закреплённые в этой папке, сверху вниз. На общий список они не влияют, и наоборот.
    #[serde(default)]
    pub pinned: Vec<i64>,
}

impl Folder {
    /// Добавляет чат или убирает. Убранный, но подходящий под правило по типу, идёт в исключения.
    pub fn set_member(&mut self, chat: i64, on: bool) {
        self.include.retain(|id| *id != chat);
        self.exclude.retain(|id| *id != chat);
        if on {
            self.include.push(chat);
        } else {
            self.pinned.retain(|id| *id != chat);
            if self.contacts || self.non_contacts || self.groups || self.broadcasts || self.bots {
                self.exclude.push(chat);
            }
        }
    }

    /// Закреплённый чат встаёт первым и принадлежит папке; открепили — остаётся в ней.
    pub fn set_pin(&mut self, chat: i64, on: bool) {
        self.pinned.retain(|id| *id != chat);
        if on {
            self.pinned.insert(0, chat);
            self.exclude.retain(|id| *id != chat);
            if !self.include.contains(&chat) {
                self.include.push(chat);
            }
        }
    }

    pub fn contains(&self, chat: &Chat) -> bool {
        // Как в Telegram: явно добавленный чат остаётся всегда, потом исключения, потом правила по типу.
        if self.include.contains(&chat.id) {
            return true;
        }
        if self.exclude.contains(&chat.id) || (self.exclude_read && chat.unread == 0) || (self.exclude_archived && chat.archived) {
            return false;
        }
        match chat.kind {
            ChatKind::Contact => self.contacts,
            ChatKind::NonContact => self.non_contacts,
            ChatKind::Group => self.groups,
            ChatKind::Channel => self.broadcasts,
            ChatKind::Bot => self.bots,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum MediaKind {
    Photo,
    Video,
    Voice,
    Audio,
    Sticker,
    File,
    /// Звонок в переписке: `duration` — длительность, `label` — чем кончился, `animated` — видеозвонок.
    Call,
    /// Контакт, опрос, геопозиция и прочее: показываем только подпись.
    Other,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MediaInfo {
    pub kind: MediaKind,
    /// Имя файла, эмодзи стикера или подпись для `Other`.
    pub label: String,
    pub size: u64,
    pub w: i32,
    pub h: i32,
    pub duration: i32,
    /// Стикер, который нельзя показать картинкой (анимированный или видео).
    pub animated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll: Option<Box<crate::poll::Poll>>,
    /// Волна голосового, как её шлёт Telegram: по 5 бит на отсчёт.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waveform: Vec<u8>,
    /// Голосовое ещё не прослушано (своё — собеседником).
    #[serde(default)]
    pub unplayed: bool,
}

impl Msg {
    /// Даст ли Telegram изменить это сообщение: своё, не пересланное и с текстом или подписью.
    pub fn can_edit(&self) -> bool {
        let fixed = self.media.as_ref().is_some_and(|m| m.poll.is_some() || matches!(m.kind, MediaKind::Sticker | MediaKind::Other));
        self.outgoing && self.forwarded.is_none() && !fixed
    }

    /// Запоминает текст, который только что заменили.
    pub fn remember_text(&mut self, old: String, at: i64) {
        self.history_at.resize(self.history.len(), 0);
        self.history.push(old);
        self.history_at.push(at);
    }

    /// Все версии от первой к нынешней и время, с которого каждая действует (0 — неизвестно).
    pub fn versions(&self) -> Vec<(&str, i64)> {
        let texts = self.history.iter().map(String::as_str).chain([self.text.as_str()]);
        let since = |i: usize| match i {
            0 => self.date,
            _ => self.history_at.get(i - 1).copied().unwrap_or(0),
        };
        texts.enumerate().map(|(i, text)| (text, since(i))).collect()
    }

    pub fn poll(&self) -> Option<&crate::poll::Poll> {
        self.media.as_ref()?.poll.as_deref()
    }

    /// Чем показать сообщение одной строкой: у опроса нет своего текста.
    pub fn line(&self) -> String {
        if let Some(service) = &self.service {
            return service.clone();
        }
        match self.poll() {
            Some(p) if self.text.is_empty() => p.preview(),
            _ => crate::markup::mask(&self.text, &self.spans),
        }
    }

    /// Строка для шапки ответа: сообщение без текста называется тем, что в нём лежит.
    pub fn quote_line(&self) -> String {
        let line = self.line();
        let Some(media) = self.media.as_ref().filter(|_| line.is_empty()) else { return line };
        match media.kind {
            MediaKind::Photo => tr("Фотография", "Photo").to_string(),
            MediaKind::Video => tr("Видео", "Video").to_string(),
            MediaKind::Voice => tr("Голосовое сообщение", "Voice message").to_string(),
            MediaKind::Sticker => tr("Стикер", "Sticker").to_string(),
            _ if !media.label.is_empty() => media.label.clone(),
            _ => tr("Вложение", "Attachment").to_string(),
        }
    }
}

impl Span {
    /// Участок не пуст, лежит в тексте и не режет букву пополам.
    pub fn fits(&self, text: &str) -> bool {
        !self.range.is_empty() && text.get(self.range.clone()).is_some()
    }
}

/// Цитата для ответа. `offset` — в кодовых единицах UTF-16, как считает Telegram.
#[derive(Clone, Debug, PartialEq)]
pub struct Quote {
    pub text: String,
    pub offset: i32,
    pub spans: Vec<Span>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Link {
    /// Сети нет.
    Waiting,
    Connecting,
    /// Связь вернулась, дочитываем пропущенное.
    Updating,
    #[default]
    Online,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Msg {
    /// Часть сообщения, на которую отвечают, если ответ с цитатой.
    #[serde(default)]
    pub quote: Option<String>,
    pub id: i32,
    pub chat_id: i64,
    pub outgoing: bool,
    pub sender: String,
    pub text: String,
    pub date: i64,
    pub reply_to: Option<i32>,
    pub edited: bool,
    pub spans: Vec<Span>,
    pub reactions: Vec<Reaction>,
    /// Служебное сообщение («закрепил сообщение» и т. п.): показывается по центру.
    pub service: Option<String>,
    /// Своё сообщение прочитано собеседником (считается окном, не приходит от Telegram).
    #[serde(default)]
    pub read: bool,
    #[serde(default)]
    pub media: Option<MediaInfo>,
    /// От кого переслано, если это пересланное сообщение.
    #[serde(default)]
    pub forwarded: Option<String>,
    /// Удалено на стороне Telegram, но оставлено у нас.
    #[serde(default)]
    pub deleted: bool,
    /// Прежние тексты изменённого сообщения, от старых к новым.
    #[serde(default)]
    pub history: Vec<String>,
    /// Когда заметили замену каждого прежнего текста (unix). У сохранённых прошлыми сборками пусто
    /// или 0: время неизвестно.
    #[serde(default)]
    pub history_at: Vec<i64>,
    /// Карточка ссылки, которую Telegram приложил к сообщению.
    #[serde(default)]
    pub link: Option<LinkPreview>,
    /// Номер альбома: сообщения с одним номером показываются вместе.
    #[serde(default)]
    pub group: Option<i64>,
    /// Тема форума по номеру её первого сообщения; 0 — общая тема или обычный чат.
    #[serde(default)]
    pub topic: i32,
    /// Кнопки или клавиатура, приложенные ботом.
    #[serde(default)]
    pub markup: Option<Box<crate::bots::Markup>>,
    /// Вне тем форума: начало ветки ответов, в которой лежит сообщение; 0 — не ответ.
    #[serde(default)]
    pub thread: i32,
    /// Комментарии под постом канала; `None` — их тут нет.
    #[serde(default)]
    pub replies: Option<crate::comments::Replies>,
    /// Номер автора: по нему находится его фото в группе. 0 — неизвестен.
    #[serde(default)]
    pub sender_id: i64,
    /// Сколько раз посмотрели пост канала; 0 — не считают.
    #[serde(default)]
    pub views: i32,
    /// Подпись автора поста в канале.
    #[serde(default)]
    pub signature: String,
}

impl Msg {
    /// Пустое сообщение: основа для демо и проверок.
    pub fn blank(id: i32) -> Msg {
        Msg { id, chat_id: 1, outgoing: false, sender: String::new(), text: String::new(), date: 0, reply_to: None, edited: false, spans: Vec::new(), reactions: Vec::new(), service: None, read: false, media: None, forwarded: None, deleted: false, history: Vec::new(), history_at: Vec::new(), link: None, group: None, topic: 0, sender_id: 0, views: 0, signature: String::new(), markup: None, thread: 0, replies: None, quote: None }
    }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LinkPreview {
    pub url: String,
    pub site: String,
    pub title: String,
    pub description: String,
    /// Есть картинка: она придёт как обычное превью этого сообщения.
    pub photo: bool,
}

/// Клетки QR-кода по строкам. В нём токен входа, поэтому в отладочный вывод клетки не идут.
#[derive(Clone, Default, PartialEq)]
pub struct QrMatrix {
    pub side: usize,
    pub dark: Vec<bool>,
}

impl std::fmt::Debug for QrMatrix {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("QrMatrix(..)")
    }
}

/// На каком шаге входа мы находимся.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Connecting,
    /// Нет ключей Telegram API: просим ввести свои.
    NeedKeys,
    NeedPhone,
    /// Вход по QR-коду; пустая матрица, пока код не получен.
    NeedQr(QrMatrix),
    NeedCode,
    NeedPassword { hint: String },
    Ready { me: String },
}

/// Тема в группе с темами.
#[derive(Clone, Debug, PartialEq)]
pub struct Topic {
    /// Номер первого сообщения темы; у общей темы 1.
    pub id: i32,
    pub title: String,
    pub last_text: String,
    pub unread: i32,
    pub read_outbox: i32,
    /// Цвет значка, 0xRRGGBB.
    pub color: u32,
    pub pinned: bool,
    pub closed: bool,
}

/// Лежит ли сообщение с такой темой в открытой теме. У общей темы номер 1, а её сообщения помечены нулём.
pub fn in_topic(msg_topic: i32, open: i32) -> bool {
    msg_topic.max(1) == open
}

/// Что окно просит у Telegram-части.
#[derive(Debug)]
pub enum Cmd {
    /// Окно переписки вокруг отметки «прочитано».
    Unread { chat: i64, mark: i32 },
    /// Следующие сообщения после `after`: переписка открыта не с конца.
    Newer { chat: i64, after: i32 },
    /// Сообщения до `max_id` побывали на экране.
    ReadUpTo { chat: i64, max_id: i32 },
    /// Поиск сообщений по всем чатам; `more` — следующая порция.
    SearchAll { query: String, more: bool, kind: crate::msg_search::Kind },
    Phone(String),
    Code(String),
    Password(String),
    /// Войти по QR-коду.
    Qr,
    /// Вернуться ко входу по номеру.
    QrCancel,
    /// Выйти из открытого аккаунта (сессия отзывается на сервере).
    SignOut,
    OpenChat(i64),
    /// Список тем группы.
    Topics { chat: i64 },
    OpenTopic { chat: i64, topic: i32 },
    TopicOlder { chat: i64, topic: i32, before_id: i32 },
    ReadTopic { chat: i64, topic: i32, max_id: i32 },
    /// Подгрузить сообщения старше `before_id`.
    LoadOlder { chat: i64, before_id: i32 },
    Send { chat: i64, text: String, reply_to: Option<i32>, quote: Option<Quote> },
    Edit { chat: i64, id: i32, text: String },
    React { chat: i64, id: i32, emoji: String, remove: bool, recent: bool },
    /// Какие реакции предложить в чате: ответ — `Event::ReactionsFor`.
    ReactionsFor { chat: i64 },
    MarkRead { chat: i64 },
    /// Голосовое прослушали: сообщить отправителю.
    ReadContents { chat: i64, id: i32 },
    /// Упоминания в чате увидены.
    ReadMentions { chat: i64 },
    /// Черновик чата для других устройств; пустой — убрать.
    SaveDraft { chat: i64, text: String },
    /// Узнать, что за приглашением или набором стикеров.
    CheckInvite(crate::find::Invite),
    /// Согласие: вступить или добавить набор.
    AcceptInvite(crate::find::Invite),
    /// Свои `api_id` и `api_hash` с my.telegram.org.
    Keys { id: String, hash: String },
    Mute { chat: i64, on: bool },
    /// Выключить звук на время.
    MuteFor { chat: i64, seconds: i32 },
    /// Закрепить чат вверху списка или открепить.
    PinChat { chat: i64, on: bool },
    /// Закрепить или открепить чат внутри папки.
    PinInFolder { folder: i32, chat: i64, on: bool },
    /// Добавить чат в папку или убрать из неё.
    FolderChat { folder: i32, chat: i64, on: bool },
    /// Когда собеседник прочитал своё сообщение в личном чате.
    ReadDate { chat: i64, id: i32 },
    /// Новый порядок закреплённых: в папке `folder`, без неё — в общем списке или в архиве.
    ReorderPins { folder: Option<i32>, archived: bool, order: Vec<i64> },
    /// Открыть «Избранное».
    OpenSaved,
    /// Найти людей, группы и каналы по всему Telegram.
    Find { query: String },
    /// Открыть `t.me/<имя>`, при `msg` — на этом сообщении.
    OpenLink { username: String, msg: Option<i32> },
    /// Вступить в группу или подписаться на канал.
    Join { chat: i64 },
    Archive { chat: i64, on: bool },
    MarkUnread { chat: i64, on: bool },
    CancelDownload { chat: i64, id: i32 },
    Forward { from: i64, to: i64, id: i32 },
    Info { chat: i64 },
    /// Спросить последнее сообщение чата для списка.
    Preview { chat: i64 },
    /// Скачать вложение сообщения и открыть его.
    Download { chat: i64, id: i32 },
    /// Видео для окна просмотра: играть, не дожидаясь всего файла.
    Stream { chat: i64, id: i32 },
    /// Несколько файлов уходят альбомами; подпись и ответ достаются первому.
    /// `root` — начало темы или ветки комментариев: без него вторая часть альбомов ушла бы мимо неё.
    SendFiles { chat: i64, paths: Vec<std::path::PathBuf>, caption: String, reply_to: Option<i32>, root: Option<i32> },
    /// Прервать то, что грузится прямо сейчас.
    CancelUpload,
    Search { chat: i64, query: String },
    /// Загрузить историю вокруг сообщения (переход из поиска).
    Jump { chat: i64, id: i32 },
    Pin { chat: i64, id: i32, pin: bool },
    /// Недавние стикеры и список установленных наборов.
    Stickers,
    /// Стикеры одного набора.
    StickerSet { set: i64 },
    /// Картинки стикеров для сетки.
    StickerThumbs { ids: Vec<i64> },
    /// Сообщения по номерам: те, на которые отвечают в открытом чате.
    Replied { chat: i64, ids: Vec<i32> },
    SendSticker { chat: i64, id: i64, reply_to: Option<i32> },
    SendVoice { chat: i64, voice: Voice, reply_to: Option<i32> },
    /// Выделенные сообщения: переслать и удалить разом.
    ForwardMany { from: i64, to: i64, ids: Vec<i32> },
    DeleteMany { chat: i64, ids: Vec<i32>, revoke: bool },
    /// Стереть переписку, оставив чат; `revoke` — и у собеседника.
    ClearHistory { chat: i64, revoke: bool },
    /// Удалить личный чат или выйти из группы и канала.
    DeleteChat { chat: i64, revoke: bool },
    /// Участники группы для подсказок по «@».
    Mentions { chat: i64 },
    /// Группы и каналы: создание и участники.
    Group(crate::groups::Request),
    /// Экран «Изменить» группы или канала.
    Manage { chat: i64, request: crate::manage::Request },
    Account(crate::account::Request),
    Me(crate::me::Request),
    /// Общие медиа чата для профиля.
    Shared(crate::shared::Request),
    Export(crate::export::Request),
    Poll(crate::poll::Request),
    /// Без звука, по расписанию и список запланированных, см. `schedule.rs`.
    Scheduled(crate::schedule::Request),
    Bot(crate::bots::Request),
    Translate { chat: i64, id: i32, lang: &'static str },
    /// Перевести набранный, ещё не отправленный текст.
    TranslateText { ticket: u64, text: String, lang: &'static str },
    /// Когда собеседник был в сети.
    Seen { chat: i64 },
    Stories(crate::stories::Request),
    Call(crate::calls::Request),
    /// Обсуждение поста канала, см. `comments.rs`.
    Comments(crate::comments::Request),
    /// Чат «Ответы», см. `replies.rs`.
    Replies(crate::replies::Request),
}

/// Участник, которого можно упомянуть.
#[derive(Clone, Debug, PartialEq)]
pub struct Mention {
    pub id: i64,
    pub name: String,
    /// Имя пользователя без `@`; пустое, если его нет.
    pub username: String,
}

/// Стикер в панели: номер его файла у Telegram и эмодзи, которому он соответствует.
#[derive(Clone, Debug, PartialEq)]
pub struct Sticker {
    pub id: i64,
    pub emoji: String,
}

/// Записанное и готовое к отправке голосовое.
#[derive(Clone, Debug, PartialEq)]
pub struct Voice {
    /// Ogg/Opus во временной папке.
    pub path: std::path::PathBuf,
    pub seconds: u32,
    /// Уровни громкости в упаковке Telegram.
    pub waveform: Vec<u8>,
}

/// Сведения о чате для панели профиля.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatInfo {
    pub username: String,
    pub phone: String,
    pub about: String,
    /// Число участников группы или канала (0, если неизвестно).
    pub members: i32,
    pub list: Vec<String>,
}

/// Что Telegram-часть сообщает окну.
#[derive(Debug)]
pub enum Event {
    /// Докуда прочитаны входящие в чатах списка.
    ReadMarks(Vec<(i64, i32)>),
    UnreadAt { chat: i64, msgs: Vec<Msg>, mark: i32, end: bool },
    Newer { chat: i64, after: i32, msgs: Vec<Msg>, end: bool },
    SearchedAll { query: String, kind: crate::msg_search::Kind, result: Result<(Vec<crate::msg_search::Hit>, bool), String> },
    Phase(Phase),
    /// Выход выполнен, данные аккаунта можно стирать.
    SignedOut,
    /// Ошибка, которую стоит показать (неверный код и т. п.).
    Error(String),
    Chats(Vec<Chat>),
    Topics { chat: i64, list: Vec<Topic> },
    /// Сообщения открытой темы; как `History`.
    TopicHistory { chat: i64, topic: i32, msgs: Vec<Msg>, older: bool },
    /// Сообщения чата от старых к новым. `older` — это подгрузка вверх.
    History { chat: i64, msgs: Vec<Msg>, older: bool },
    New(Msg),
    Edited(Msg),
    /// Изменились только реакции (текст и пометка «изменено» не трогаем).
    Reacted(Msg),
    /// Реакции поменялись с чужой стороны; `min` — без пометок «моя».
    Reactions { chat: i64, id: i32, list: Vec<Reaction>, min: bool },
    ReactionsFor { chat: i64, offer: crate::reactions::Offer },
    PinnedChat { chat: i64, on: bool },
    ReadDate { chat: i64, id: i32, date: i64 },
    /// Открыть чат, которого в списке может не быть.
    Open { found: Box<crate::find::Found>, msg: Option<i32> },
    Found { query: String, list: Vec<crate::find::Found> },
    Joined { chat: i64 },
    /// Номер переписки с собой: позвонить туда нельзя.
    Myself(i64),
    /// Группы и каналы, куда писать нельзя: весь список.
    ReadOnly(Vec<i64>),
    /// Чаты, где есть непрочитанные упоминания: весь список.
    Mentioned(Vec<i64>),
    /// Черновики из Telegram.
    Drafts(Vec<(i64, String)>),
    Invite(Box<crate::find::Preview>),
    /// Набор добавлен.
    StickersAdded(String),
    /// В этом сообщении меня упомянули; приходит перед ним самим.
    Mention { chat: i64, id: i32 },
    /// Порядок закреплённых чатов сверху вниз.
    PinOrder { order: Vec<i64>, archived: bool },
    /// Чаты убрали в архив или вернули (с другого устройства или сервером).
    Archived(Vec<(i64, bool)>),
    Info { chat: i64, info: ChatInfo },
    /// Кто-то печатает (`on`) или перестал.
    Typing { chat: i64, on: bool },
    /// Собеседник прочитал свои до `max_id`.
    /// Сколько непрочитанных осталось (прочитано здесь или на другом устройстве).
    ReadInbox { chat: i64, unread: i32, max: i32 },
    /// Поменялись пометки чата; `None` — без изменений.
    ChatFlags { chat: i64, muted: Option<bool>, archived: Option<bool>, unread_mark: Option<bool> },
    /// Сообщение не ушло: возвращаем набранное, чтобы оно не пропало.
    SendFailed { chat: i64, text: String, reply_to: Option<i32>, edit: Option<i32>, error: String },
    /// Голосовое не ушло: запись остаётся для повтора.
    VoiceFailed { chat: i64, voice: Voice, reply_to: Option<i32>, error: String },
    /// Не скачалось только это вложение; остальные загрузки идут дальше.
    DownloadFailed { chat: i64, id: i32, error: String },
    /// Сколько процентов вложения уже скачано.
    Progress { chat: i64, id: i32, percent: u8 },
    /// Видео начало качаться: окно может играть из него.
    Streaming { chat: i64, id: i32, stream: std::sync::Arc<crate::stream::Stream> },
    /// Оно скачано целиком.
    StreamDone { chat: i64, id: i32, stream: std::sync::Arc<crate::stream::Stream> },
    /// Сообщение ушло, но прочитать его не вышло: переспросить переписку.
    Resync(i64),
    /// Состояние связи с Telegram.
    Net(Link),
    /// Сообщения этого чата ждут связи, чтобы уйти.
    Waiting { chat: i64, on: bool },
    /// Ход отправки файлов в этот чат; `None` — отправка кончилась.
    Uploading { chat: i64, percent: Option<u8> },
    ReadOutbox { chat: i64, max_id: i32 },
    /// Голосовые прослушали; без номера чата — это личные чаты и обычные группы.
    ContentsRead { chat: Option<i64>, ids: Vec<i32> },
    /// Превью фото или стикера скачано.
    MediaReady { chat: i64, id: i32, path: std::path::PathBuf },
    /// Небольшой GIF скачан сам и может играть в ленте.
    GifReady { chat: i64, id: i32, path: std::path::PathBuf },
    /// Неподвижная картинка анимированного стикера: пока нет кадров или их не из чего получить.
    StillReady { chat: i64, id: i32, path: std::path::PathBuf },
    /// Файл кастомного эмодзи скачан.
    EmojiReady { id: i64, path: std::path::PathBuf },
    StickerLists { recent: Vec<Sticker>, sets: Vec<(i64, String)> },
    StickerSet { set: i64, stickers: Vec<Sticker> },
    StickerThumb { id: i64, path: std::path::PathBuf },
    Group(crate::groups::Reply),
    Mentions { chat: i64, list: Vec<Mention> },
    /// Переписка стёрта.
    Cleared { chat: i64 },
    /// Последнее сообщение чата, каким его видит сервер после удаления.
    Preview { chat: i64, top: i32, text: String, date: i64, out: bool },
    /// Чат удалён или покинут.
    ChatGone { chat: i64 },
    Manage { chat: i64, reply: crate::manage::Reply },
    Account(crate::account::Reply),
    Me(crate::me::Reply),
    Shared(crate::shared::Reply),
    Export(crate::export::Reply),
    Poll(crate::poll::Reply),
    Scheduled(crate::schedule::Reply),
    Bot(crate::bots::Reply),
    Stories(crate::stories::Reply),
    Comments(crate::comments::Reply),
    Replies(crate::replies::Reply),
    Call(crate::calls::View),
    Translated { chat: i64, id: i32, result: Result<String, String> },
    TextTranslated { ticket: u64, result: Result<String, String> },
    Seen { chat: i64, seen: crate::seen::Seen },
    /// Вложение скачано в папку «Загрузки».
    Downloaded { chat: i64, id: i32, path: std::path::PathBuf },
    SearchResults { chat: i64, query: String, msgs: Vec<Msg> },
    /// История вокруг найденного сообщения.
    Around { chat: i64, msgs: Vec<Msg>, target: i32 },
    Folders(Vec<Folder>),
    /// Закреплённое сообщение чата (последнее закреплённое).
    Pinned { chat: i64, msg: Option<Msg> },
    /// Аватарка чата скачана и лежит в файле.
    Avatar { chat: i64, path: std::path::PathBuf },
    /// Имя комментатора под постом: для кружка без фото.
    Face { id: i64, name: String },
    /// Сообщения, на которые отвечают и которых не было в ленте.
    Replied { chat: i64, msgs: Vec<Msg> },
    /// Удалены сообщения. `chat` известен только для каналов и супергрупп.
    Deleted { chat: Option<i64>, ids: Vec<i32> },
}

/// «1,2 МБ», «340 КБ».
pub fn fmt_size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1024.0 * 1024.0 * 1024.0 {
        tf!("{:.1} ГБ", "{:.1} GB", b / 1024.0 / 1024.0 / 1024.0).replace('.', ",")
    } else if b >= 1024.0 * 1024.0 {
        tf!("{:.1} МБ", "{:.1} MB", b / 1024.0 / 1024.0).replace('.', ",")
    } else if b >= 1024.0 {
        tf!("{:.0} КБ", "{:.0} KB", b / 1024.0)
    } else {
        tf!("{bytes} Б", "{bytes} B")
    }
}

/// «0:07», «1:05:09».
pub fn fmt_duration(sec: i32) -> String {
    let sec = sec.max(0);
    if sec >= 3600 {
        format!("{}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60)
    } else {
        format!("{}:{:02}", sec / 60, sec % 60)
    }
}

/// Размер картинки в пузыре: вписываем в 320×360 с сохранением пропорций.
pub fn fit_box(w: i32, h: i32) -> (f32, f32) {
    let (w, h) = if w > 0 && h > 0 { (w as f32, h as f32) } else { (320., 240.) };
    let k = (320. / w).min(360. / h).min(1.0).max(0.05);
    ((w * k).max(60.), (h * k).max(60.))
}

/// «14.11.2023» по местному времени.
pub fn fmt_date_with(unix: i64, offset: i64) -> String {
    let days = (unix + offset).div_euclid(86400) + 719468;
    let era = days.div_euclid(146097);
    let doe = days.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{d:02}.{m:02}.{y}")
}

pub fn fmt_date(unix: i64) -> String {
    fmt_date_with(unix, local_offset_secs())
}

/// Смещение местного времени от UTC в секундах (из настроек Windows).
pub fn local_offset_secs() -> i64 {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    unsafe {
        let mut tz: TIME_ZONE_INFORMATION = std::mem::zeroed();
        let id = GetTimeZoneInformation(&mut tz);
        let bias = tz.Bias + if id == 2 { tz.DaylightBias } else { tz.StandardBias };
        -(bias as i64) * 60
    }
}

pub fn fmt_time_with(unix: i64, offset: i64) -> String {
    let secs = (unix + offset).rem_euclid(86400);
    format!("{:02}:{:02}", secs / 3600, (secs % 3600) / 60)
}

/// Время без секунд: для списка чатов.
pub fn fmt_time_short(unix: i64) -> String {
    use std::sync::OnceLock;
    static OFFSET: OnceLock<i64> = OnceLock::new();
    fmt_time_with(unix, *OFFSET.get_or_init(local_offset_secs))
}

/// Время сообщения: с секундами, если так выбрано в настройках cielgram.
pub fn fmt_time(unix: i64) -> String {
    let short = fmt_time_short(unix);
    if crate::extras::seconds() { format!("{short}:{:02}", unix.rem_euclid(60)) } else { short }
}

/// Отражает новое сообщение в списке чатов без запроса к серверу: текст, время, счётчик и порядок.
/// Сообщение уже учтено в списке чатов: пришло повторно или раньше, чем список перечитали.
pub fn already_listed(chats: &[Chat], chat: i64, id: i32) -> bool {
    chats.iter().any(|c| c.id == chat && id <= c.top)
}

/// `seen` значит, что чат открыт и на него смотрят. Возвращает `false`, если чата в списке нет.
pub fn bump_chat(chats: &mut Vec<Chat>, chat: i64, id: i32, text: &str, date: i64, outgoing: bool, seen: bool) -> bool {
    let Some(at) = chats.iter().position(|c| c.id == chat) else { return false };
    // Счётчик и порядок уже с сервера: второй раз не считаем.
    if id <= chats[at].top {
        return true;
    }
    let mut c = chats.remove(at);
    c.top = id;
    c.last_text = text.to_string();
    c.last_out = outgoing;
    c.last_date = c.last_date.max(date);
    c.unread = if outgoing || seen { 0 } else { c.unread + 1 };
    // Закреплённые остаются на своих местах, остальные поднимаются сразу под них.
    let to = if c.pinned { at } else { place(chats, c.archived, i64::MAX) };
    chats.insert(to, c);
    true
}

/// Закрепили чат — он встаёт первым; открепили — на своё место по времени среди остальных.
pub fn set_pinned(chats: &mut Vec<Chat>, chat: i64, on: bool) {
    let Some(at) = chats.iter().position(|c| c.id == chat && c.pinned != on) else { return };
    let mut c = chats.remove(at);
    c.pinned = on;
    let to = if on { 0 } else { place(chats, c.archived, c.last_date) };
    chats.insert(to, c);
}

/// Куда встаёт незакреплённый чат с такой датой среди своих: архив и общий список не смешиваются.
fn place(chats: &[Chat], archived: bool, date: i64) -> usize {
    let own = |x: &Chat| x.archived == archived;
    chats
        .iter()
        .position(|x| own(x) && !x.pinned && x.last_date <= date)
        .or_else(|| chats.iter().rposition(own).map(|i| i + 1))
        .unwrap_or(if archived { chats.len() } else { 0 })
}

/// Убрали в архив или вернули: закрепление не переносится, чат встаёт по времени.
pub fn set_archived(chats: &mut Vec<Chat>, chat: i64, on: bool) {
    let Some(at) = chats.iter().position(|c| c.id == chat && c.archived != on) else { return };
    let mut c = chats.remove(at);
    c.archived = on;
    c.pinned = false;
    let to = place(chats, on, c.last_date);
    chats.insert(to, c);
}

/// Новый порядок закреплённых с другого устройства: у общего списка и архива он свой.
pub fn pin_order(chats: &mut Vec<Chat>, order: &[i64], archived: bool) {
    let gone: Vec<i64> = chats.iter().filter(|c| c.pinned && c.archived == archived && !order.contains(&c.id)).map(|c| c.id).collect();
    for id in gone {
        set_pinned(chats, id, false);
    }
    for id in order.iter().rev() {
        let Some(at) = chats.iter().position(|c| c.id == *id && c.archived == archived) else { continue };
        let mut c = chats.remove(at);
        c.pinned = true;
        chats.insert(0, c);
    }
}

/// Перетащили закреплённый `from` на закреплённый `onto`: он встаёт на его место.
pub fn move_pin(order: &[i64], from: i64, onto: i64) -> Option<Vec<i64>> {
    let at = order.iter().position(|id| *id == from)?;
    let to = order.iter().position(|id| *id == onto)?;
    if at == to {
        return None;
    }
    let mut order = order.to_vec();
    let moved = order.remove(at);
    order.insert(to, moved);
    Some(order)
}

/// В урезанном обновлении нет пометок «моя»: берём их из того, что уже знаем.
pub fn keep_mine(old: &[Reaction], new: &mut [Reaction]) {
    for r in new {
        r.mine = old.iter().any(|o| o.mine && o.emoji == r.emoji);
    }
}

/// Изменили последнее сообщение чата: в списке виден новый текст.
pub fn edit_preview(chats: &mut [Chat], chat: i64, id: i32, text: &str) {
    if let Some(c) = chats.iter_mut().find(|c| c.id == chat && c.top == id) {
        c.last_text = text.to_string();
    }
}

/// Чаты, у которых удалили последнее сообщение. Без номера чата удаление относится
/// к обычным чатам, не к каналам.
pub fn lost_previews(chats: &[Chat], chat: Option<i64>, ids: &[i32]) -> Vec<i64> {
    chats
        .iter()
        .filter(|c| chat.map_or(c.id > -1_000_000_000_000, |x| c.id == x) && ids.contains(&c.top))
        .map(|c| c.id)
        .collect()
}

/// Новое последнее сообщение после удаления (`top` 0 — переписка пуста). Место в списке
/// не меняется: его поправит следующее перечитывание.
pub fn set_preview(chats: &mut [Chat], chat: i64, top: i32, text: &str, date: i64, out: bool) {
    let Some(c) = chats.iter_mut().find(|c| c.id == chat) else { return };
    c.top = top;
    c.last_text = text.to_string();
    c.last_out = out;
    if top != 0 {
        c.last_date = date;
    }
}

/// Какие строки ленты заменить, чтобы из списка номеров `old` получился `new`.
pub fn splices(old: &[i32], new: &[i32]) -> Vec<(std::ops::Range<usize>, usize)> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < old.len() || j < new.len() {
        if i < old.len() && j < new.len() && old[i] == new[j] {
            (i, j) = (i + 1, j + 1);
            continue;
        }
        let (from, added) = (i, j);
        // Оба списка идут по возрастанию номеров: меньший номер есть только с одной стороны.
        while i < old.len() && (j == new.len() || old[i] < new[j]) {
            i += 1;
        }
        while j < new.len() && (i == old.len() || new[j] < old[i]) {
            j += 1;
        }
        out.push((from..i, j - added));
    }
    // С конца: тогда ранние номера строк не съезжают.
    out.reverse();
    out
}

/// Возвращает в список сохранённое: прежние тексты и удалённые сообщения.
/// `tail` значит, что список доходит до самых новых сообщений.
pub fn merge_kept(msgs: &mut Vec<Msg>, kept: &std::collections::BTreeMap<i32, Msg>, tail: bool, deleted: bool) {
    if kept.is_empty() {
        return;
    }
    let from = msgs.first().map_or(0, |m| m.id);
    let to = if tail { i32::MAX } else { msgs.last().map_or(0, |m| m.id) };
    for m in msgs.iter_mut() {
        if let Some(k) = kept.get(&m.id) {
            m.history = k.history.clone();
            m.history_at = k.history_at.clone();
        }
    }
    for k in kept.values().filter(|k| deleted && k.deleted && k.id >= from && k.id <= to) {
        match msgs.binary_search_by_key(&k.id, |m| m.id) {
            Ok(at) => msgs[at].deleted = true,
            Err(at) => msgs.insert(at, k.clone()),
        }
    }
}

/// Telegram считает позиции в единицах UTF-16, а Rust режет строки по байтам.
pub fn utf16_range(text: &str, offset: i32, len: i32) -> std::ops::Range<usize> {
    let byte_at = |units: i32| {
        let mut seen = 0i32;
        for (byte, ch) in text.char_indices() {
            if seen >= units {
                return byte;
            }
            seen += ch.len_utf16() as i32;
        }
        text.len()
    };
    let start = byte_at(offset.max(0));
    let end = byte_at(offset.saturating_add(len).max(0));
    start..end.max(start)
}

/// Черновики: что набрано в поле ввода каждого чата, пока открыт другой.
#[derive(Default, Debug)]
pub struct Drafts(std::collections::HashMap<i64, String>, std::collections::HashMap<i64, String>);

impl Drafts {
    /// Запоминает текст чата; пустой или из одних пробелов — удаляет черновик.
    pub fn save(&mut self, chat: i64, text: &str) {
        if text.trim().is_empty() {
            self.0.remove(&chat);
        } else {
            self.0.insert(chat, text.to_string());
        }
    }

    pub fn get(&self, chat: i64) -> &str {
        self.0.get(&chat).map(String::as_str).unwrap_or("")
    }

    /// Что отправить в Telegram: `None` — там уже это.
    pub fn push(&mut self, chat: i64, text: &str) -> Option<String> {
        let text = if text.trim().is_empty() { "" } else { text };
        if self.1.get(&chat).map_or("", String::as_str) == text {
            return None;
        }
        self.1.insert(chat, text.to_string());
        Some(text.to_string())
    }

    /// Черновик из Telegram (набран на другом устройстве). `local` — что написано здесь.
    /// Возвращает текст, если он должен заменить здешний: здесь с прошлой сверки не писали.
    pub fn remote(&mut self, chat: i64, text: &str, local: &str) -> Option<String> {
        let before = self.1.insert(chat, text.to_string()).unwrap_or_default();
        let untouched = local.trim().is_empty() || local == before;
        if !untouched || local == text {
            return None;
        }
        self.save(chat, text);
        Some(text.to_string())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_quote_of_media_without_text_names_it() {
        use super::{MediaInfo, MediaKind, Msg};
        let media = MediaInfo { kind: MediaKind::Voice, label: String::new(), size: 0, w: 0, h: 0, duration: 2, animated: false, poll: None, waveform: Vec::new(), unplayed: false };
        let voice = Msg { media: Some(media), ..Msg::blank(1) };
        assert!(!voice.quote_line().is_empty());
        assert_eq!(Msg { text: "подпись".into(), ..voice }.quote_line(), "подпись");
    }

    #[test]
    fn only_own_words_can_be_edited() {
        use super::{MediaInfo, MediaKind, Msg};
        let own = Msg { outgoing: true, ..Msg::blank(1) };
        assert!(own.can_edit());
        assert!(!Msg::blank(1).can_edit());
        assert!(!Msg { forwarded: Some("x".into()), ..own.clone() }.can_edit());
        let with = |kind| Msg { media: Some(MediaInfo { kind, label: String::new(), size: 0, w: 0, h: 0, duration: 0, animated: false, poll: None, waveform: Vec::new(), unplayed: false }), ..own.clone() };
        assert!(with(MediaKind::Photo).can_edit());
        assert!(with(MediaKind::Voice).can_edit());
        assert!(!with(MediaKind::Sticker).can_edit());
        assert!(!with(MediaKind::Other).can_edit());
    }

    #[test]
    fn the_chat_list_follows_edits_and_deletions_of_the_last_message() {
        let chat = |id, top| super::Chat { id, name: String::new(), last_text: "было".into(), last_date: 50, unread: 0, kind: super::ChatKind::Contact, last_out: false, read_outbox: 0, username: String::new(), pinned: false, muted: false, archived: false, unread_mark: false, forum: false, top };
        let mut chats = vec![chat(1, 10), chat(-1_000_000_000_005, 10), chat(2, 11)];
        super::edit_preview(&mut chats, 1, 9, "не то");
        super::edit_preview(&mut chats, 2, 11, "стало");
        assert_eq!((chats[0].last_text.as_str(), chats[2].last_text.as_str()), ("было", "стало"));
        assert_eq!(super::lost_previews(&chats, None, &[10]), [1]);
        assert_eq!(super::lost_previews(&chats, Some(-1_000_000_000_005), &[10]), [-1_000_000_000_005]);
        assert!(super::lost_previews(&chats, Some(2), &[10]).is_empty());
        super::set_preview(&mut chats, 1, 9, "раньше", 40, false);
        assert_eq!((chats[0].top, chats[0].last_text.as_str(), chats[0].last_date), (9, "раньше", 40));
        super::set_preview(&mut chats, 1, 0, "", 0, false);
        assert_eq!((chats[0].last_text.as_str(), chats[0].last_date), ("", 40));
    }

    use super::*;

    #[test]
    fn general_topic_takes_unmarked_messages() {
        assert!(in_topic(0, 1) && in_topic(1, 1) && in_topic(100, 100));
        assert!(!in_topic(0, 100) && !in_topic(100, 1));
    }

    #[test]
    fn kept_messages_come_back() {
        let msg = |id: i32| Msg { id, chat_id: 1, outgoing: false, sender: String::new(), text: format!("{id}"), date: 0, reply_to: None, edited: false, spans: Vec::new(), reactions: Vec::new(), service: None, read: false, media: None, forwarded: None, deleted: false, history: Vec::new(), history_at: Vec::new(), link: None, group: None, topic: 0, sender_id: 0, views: 0, signature: String::new(), markup: None, thread: 0, replies: None, quote: None };
        let mut kept = std::collections::BTreeMap::new();
        kept.insert(2, Msg { deleted: true, ..msg(2) });
        kept.insert(3, Msg { history: vec!["было".into()], ..msg(3) });
        kept.insert(9, Msg { deleted: true, ..msg(9) });
        let mut list = vec![msg(1), msg(3), msg(4)];
        merge_kept(&mut list, &kept, false, true);
        assert_eq!(list.iter().map(|m| m.id).collect::<Vec<_>>(), [1, 2, 3, 4]);
        assert_eq!(list[2].history, ["было"]);
        merge_kept(&mut list, &kept, true, true);
        assert_eq!(list.last().map(|m| (m.id, m.deleted)), Some((9, true)));
    }

    #[test]
    fn pinning_reorders_the_list() {
        let chat = |id, pinned, last_date| Chat { id, name: String::new(), last_text: String::new(), last_date, unread: 0, kind: ChatKind::Group, last_out: false, read_outbox: 0, username: String::new(), pinned, muted: false, archived: false, unread_mark: false, forum: false, top: 0 };
        let ids = |l: &[Chat]| l.iter().map(|c| c.id).collect::<Vec<_>>();
        let mut list = vec![chat(1, true, 10), chat(2, false, 90), chat(3, false, 50)];
        super::set_pinned(&mut list, 3, true);
        assert_eq!(ids(&list), [3, 1, 2]);
        super::set_pinned(&mut list, 3, false);
        assert_eq!(ids(&list), [1, 2, 3]);
        super::pin_order(&mut list, &[3, 1], false);
        assert_eq!(ids(&list), [3, 1, 2]);
        super::pin_order(&mut list, &[1], false);
        assert_eq!(ids(&list), [1, 2, 3]);
        let old = [super::Reaction { emoji: "👍".into(), count: 1, mine: true }];
        let mut new = [super::Reaction { emoji: "👍".into(), count: 2, mine: false }];
        super::keep_mine(&old, &mut new);
        assert!(new[0].mine);
    }

    #[test]
    fn new_message_moves_chat_under_pinned() {
        let chat = |id, pinned| Chat { id, name: String::new(), last_text: String::new(), last_date: 0, unread: 0, kind: ChatKind::Group, last_out: false, read_outbox: 0, username: String::new(), pinned, muted: false, archived: false, unread_mark: false, forum: false, top: 0 };
        let mut list = vec![chat(1, true), chat(2, false), chat(3, false)];
        assert!(bump_chat(&mut list, 3, 5, "привет", 10, false, false));
        assert_eq!(list.iter().map(|c| c.id).collect::<Vec<_>>(), [1, 3, 2]);
        assert_eq!((list[1].unread, list[1].last_text.as_str()), (1, "привет"));
        assert!(!bump_chat(&mut list, 9, 5, "", 0, false, false));
    }

    #[test]
    fn message_already_in_dialog_list_is_not_counted_again() {
        // Список чатов с сервера: два непрочитанных, последнее сообщение №20.
        let mut list = vec![
            Chat { id: 1, name: String::new(), last_text: "другой".into(), last_date: 50, unread: 0, kind: ChatKind::Group, last_out: false, read_outbox: 0, username: String::new(), pinned: false, muted: false, archived: false, unread_mark: false, forum: false, top: 7 },
            Chat { id: 2, name: String::new(), last_text: "двадцатое".into(), last_date: 40, unread: 2, kind: ChatKind::Group, last_out: false, read_outbox: 0, username: String::new(), pinned: false, muted: false, archived: false, unread_mark: false, forum: false, top: 20 },
        ];
        // Догоняющие обновления приносят те же два сообщения.
        for id in [19, 20] {
            assert!(already_listed(&list, 2, id));
            bump_chat(&mut list, 2, id, "старое", 30, false, false);
        }
        assert_eq!((list[1].id, list[1].unread, list[1].last_text.as_str()), (2, 2, "двадцатое"));
        // Следующее сообщение новое: считается один раз, повтор ничего не меняет.
        assert!(!already_listed(&list, 2, 21));
        for _ in 0..2 {
            bump_chat(&mut list, 2, 21, "новое", 60, false, false);
        }
        assert_eq!((list[0].id, list[0].unread, list[0].last_text.as_str()), (2, 3, "новое"));
        assert!(!already_listed(&list, 9, 1));
    }

    #[test]
    fn utf16_offsets() {
        let t = "Привет 👋 @anna и #тест";
        // «👋» занимает две единицы UTF-16 и четыре байта.
        assert_eq!(&t[utf16_range(t, 10, 5)], "@anna");
        assert_eq!(&t[utf16_range(t, 18, 5)], "#тест");
        assert_eq!(utf16_range(t, 100, 5), t.len()..t.len());
    }
    #[test]
    fn date_format() {
        assert_eq!(fmt_date_with(1_700_000_000, 0), "14.11.2023");
        assert_eq!(fmt_date_with(1_700_000_000, 3 * 3600), "15.11.2023");
        assert_eq!(fmt_date_with(0, 0), "01.01.1970");
    }

    #[test]
    fn size_and_duration() {
        assert_eq!(fmt_size(500), "500 Б");
        assert_eq!(fmt_size(340 * 1024), "340 КБ");
        assert_eq!(fmt_size(1_300_000), "1,2 МБ");
        assert_eq!(fmt_duration(7), "0:07");
        assert_eq!(fmt_duration(3909), "1:05:09");
        let (w, h) = fit_box(1280, 960);
        assert!(w <= 320.0 && h <= 360.0 && (w / h - 4.0 / 3.0).abs() < 0.01);
        let (w, h) = fit_box(100, 100);
        assert_eq!((w, h), (100.0, 100.0));
    }

    #[test]
    fn cache_roundtrip() {
        let m = Msg {
            id: 1, chat_id: -5, outgoing: true, sender: "я".into(), text: "привет".into(), date: 7,
            reply_to: Some(3), edited: true,
            spans: vec![Span { range: 0..4, kind: SpanKind::Link("https://x.y".into()) }],
            reactions: vec![Reaction { emoji: "👍".into(), count: 2, mine: true }],
            service: None, read: true, media: None, forwarded: None, deleted: false, history: Vec::new(), history_at: Vec::new(), link: None, group: None, topic: 0, sender_id: 0, views: 0, signature: String::new(), markup: None, thread: 0, replies: None, quote: None };
        let json = serde_json::to_string(&vec![m.clone()]).unwrap();
        let back: Vec<Msg> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, vec![m]);
    }

    #[test]
    fn folder_rules() {
        let chat = |id, kind, unread| Chat { id, name: String::new(), last_text: String::new(), last_date: 0, unread, kind, last_out: false, read_outbox: 0, username: String::new(), pinned: false, muted: false, archived: false, unread_mark: false, forum: false, top: 0 };
        let f = Folder { include: vec![7], groups: true, exclude: vec![9], exclude_read: true, ..Default::default() };
        assert!(f.contains(&chat(7, ChatKind::Contact, 0)), "явно включён");
        assert!(f.contains(&chat(1, ChatKind::Group, 2)), "по типу");
        assert!(!f.contains(&chat(1, ChatKind::Group, 0)), "прочитан");
        assert!(!f.contains(&chat(9, ChatKind::Group, 5)), "исключён");
        assert!(!f.contains(&chat(2, ChatKind::Bot, 1)), "другой тип");
    }

    #[test]
    fn time_is_padded() {
        assert_eq!(fmt_time_with(3600 * 5 + 60 * 7, 0), "05:07");
        assert_eq!(fmt_time_with(3600 * 22, 3 * 3600), "01:00");
    }

    #[test]
    fn drafts_per_chat() {
        let mut s = Drafts::default();
        // Пустое при пустом не шлём.
        assert_eq!(s.push(1, "  "), None);
        assert_eq!(s.push(1, "привет"), Some("привет".into()));
        assert_eq!(s.push(1, "привет"), None);
        // Здесь не трогали — берём с телефона; дописывали — оставляем своё.
        assert_eq!(s.remote(1, "привет всем", "привет"), Some("привет всем".into()));
        assert_eq!(s.remote(1, "другое", "привет всем, я"), None);
        assert_eq!(s.remote(1, "", "другое"), Some(String::new()));
        assert_eq!(s.push(1, ""), None);
        let mut d = Drafts::default();
        assert_eq!(d.get(1), "");
        d.save(1, "привет, как д");
        d.save(2, "second");
        assert_eq!(d.get(1), "привет, как д");
        assert_eq!(d.get(2), "second");
        d.save(1, "привет, как дела");
        assert_eq!(d.get(1), "привет, как дела");
        d.save(1, "  \n ");
        assert_eq!(d.get(1), "", "пробелы — не черновик");
        assert_eq!(d.get(2), "second", "другой чат не тронут");
        d.save(2, "");
        assert_eq!(d.get(2), "");
    }

    #[test]
    fn splices_turn_the_old_list_into_the_new_one() {
        let cases: [(&[i32], &[i32]); 6] = [
            (&[1, 2, 4], &[1, 2, 3, 4]),
            (&[1, 2, 3, 4, 5], &[2, 4, 5, 6]),
            (&[], &[1]),
            (&[1], &[]),
            (&[10, 11], &[1, 2]),
            (&[1, 2], &[1, 2]),
        ];
        for (old, new) in cases {
            let mut list = old.to_vec();
            let found = splices(old, new);
            for (range, count) in found {
                // Вставляемые номера берём из `new` по месту: перед диапазоном списки уже равны после всех замен.
                let after = list.get(range.end).and_then(|id| new.iter().position(|x| x == id)).unwrap_or(new.len());
                list.splice(range, new[after - count..after].iter().copied());
            }
            assert_eq!(list, new, "{old:?} -> {new:?}");
        }
    }

    #[test]
    fn formatting_that_cuts_a_letter_is_dropped() {
        let fits = |range| Span { range, kind: SpanKind::Bold }.fits("да ok");
        assert!(fits(0..4) && fits(5..7));
        for bad in [1..4, 0..3, 5..99, 9..12, 3..3] {
            assert!(!fits(bad.clone()), "{bad:?}");
        }
    }
}

#[cfg(test)]
mod archive_tests {
    use super::*;

    fn chat(id: i64, date: i64, pinned: bool, archived: bool) -> Chat {
        Chat { id, name: String::new(), last_text: String::new(), last_date: date, unread: 0, kind: ChatKind::Group, last_out: false, read_outbox: 0, username: String::new(), pinned, muted: false, archived, unread_mark: false, forum: false, top: 0 }
    }

    fn ids(chats: &[Chat], archived: bool) -> Vec<i64> {
        chats.iter().filter(|c| c.archived == archived).map(|c| c.id).collect()
    }

    #[test]
    fn moving_between_archive_and_list_drops_the_pin() {
        let mut chats = vec![chat(1, 90, true, false), chat(2, 50, false, false), chat(3, 80, true, true), chat(4, 40, false, true)];
        set_archived(&mut chats, 1, true);
        assert_eq!(ids(&chats, true), [3, 1, 4]);
        assert!(!chats.iter().any(|c| c.id == 1 && c.pinned));
        set_archived(&mut chats, 1, false);
        assert_eq!(ids(&chats, false), [1, 2]);
    }

    #[test]
    fn archive_and_list_are_ordered_apart() {
        let mut chats = vec![chat(1, 90, true, false), chat(2, 50, false, false), chat(3, 80, true, true), chat(4, 40, false, true), chat(5, 30, false, true)];
        // Новое сообщение в архиве поднимает чат под закреплённые архива.
        assert!(bump_chat(&mut chats, 5, 1, "привет", 100, false, false));
        assert_eq!(ids(&chats, true), [3, 5, 4]);
        set_pinned(&mut chats, 3, false);
        assert_eq!(ids(&chats, true), [5, 3, 4]);
        assert_eq!(ids(&chats, false), [1, 2]);
    }

    #[test]
    fn folder_can_leave_the_archive_out() {
        let archived = chat(7, 1, false, true);
        let all = Folder { groups: true, ..Default::default() };
        assert!(all.contains(&archived));
        assert!(!Folder { exclude_archived: true, ..all.clone() }.contains(&archived));
        // Явно добавленный чат остаётся и из архива.
        assert!(Folder { include: vec![7], exclude_archived: true, ..all }.contains(&archived));
    }
}

#[cfg(test)]
mod folder_pin_tests {
    use super::*;

    #[test]
    fn pin_in_folder_adds_the_chat_to_it() {
        let mut f = Folder { pinned: vec![1], include: vec![1], exclude: vec![2], ..Default::default() };
        f.set_pin(2, true);
        assert_eq!((&f.pinned[..], &f.include[..], &f.exclude[..]), (&[2, 1][..], &[1, 2][..], &[][..]));
        f.set_pin(1, false);
        assert_eq!((&f.pinned[..], &f.include[..]), (&[2][..], &[1, 2][..]));
    }

    #[test]
    fn dragged_pin_takes_the_place_it_was_dropped_on() {
        assert_eq!(move_pin(&[1, 2, 3], 1, 3), Some(vec![2, 3, 1]));
        assert_eq!(move_pin(&[1, 2, 3], 3, 1), Some(vec![3, 1, 2]));
        assert_eq!(move_pin(&[1, 2, 3], 2, 2), None);
        assert_eq!(move_pin(&[1, 2, 3], 9, 1), None);
    }
}
