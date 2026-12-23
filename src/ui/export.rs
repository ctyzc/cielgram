//! Окно «Экспорт чата»: что сохранить, ход выгрузки и плавающая капсула, пока окно закрыто.

use std::path::PathBuf;

use gpui_kit::{
    assets::IconName,
    component::input::{InputEvent, InputState},
    prelude::FluentBuilder as _,
    *,
};

use super::{Cielgram, mac, open_path, motion};
use crate::{
    export::{Now, Options, Reply, Request, Stat, parse_day},
    lang::tr,
    model::{Cmd, fmt_size, local_offset_secs},
    theme::{self, c},
};

const LIMITS: [Option<u64>; 4] = [Some(10 << 20), Some(50 << 20), Some(200 << 20), None];

#[derive(Clone)]
struct Form {
    /// `None`: ещё проверяем, можно ли выгружать.
    allowed: Option<bool>,
    unfinished: Option<PathBuf>,
    by_dates: bool,
    photos: bool,
    videos: bool,
    voice: bool,
    files: bool,
    stickers: bool,
    limit: usize,
    html: bool,
    json: bool,
    folder: PathBuf,
}

#[derive(Clone)]
enum State {
    Setup(Form),
    Running(Stat),
    Done(PathBuf, Stat),
    Stopped(PathBuf),
    Failed(String),
}

#[derive(Clone)]
pub(super) struct Job {
    chat: i64,
    title: String,
    state: State,
    /// Лист открыт; иначе виден только ход выгрузки в капсуле.
    shown: bool,
}

impl ExportUi {
    /// Открыт лист экспорта, а не только капсула с ходом.
    pub(super) fn sheet_open(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.shown)
    }
}

pub(super) struct ExportUi {
    from: Entity<InputState>,
    to: Entity<InputState>,
    job: Option<Job>,
    error: Option<String>,
}

impl ExportUi {
    pub fn new(window: &mut Window, cx: &mut Context<Cielgram>) -> Self {
        let mut input = |hint: &'static str, cx: &mut Context<Cielgram>| {
            let state = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
            cx.subscribe_in(&state, window, |_, _, _: &InputEvent, _, cx| cx.notify()).detach();
            state
        };
        let from = input(tr("с ДД.ММ.ГГГГ", "from DD.MM.YYYY"), cx);
        let to = input(tr("по ДД.ММ.ГГГГ", "to DD.MM.YYYY"), cx);
        Self { from, to, job: None, error: None }
    }

    /// Открыт лист поверх окна.
    pub fn covering(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.shown)
    }
}

fn default_folder() -> PathBuf {
    if std::env::var_os("CIEL_DEMO").is_some() {
        return std::env::var_os("CIEL_DEMO_EXPORT_DIR").map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("cielgram-rs-demo-export"));
    }
    std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Downloads")).unwrap_or_else(|| PathBuf::from("."))
}

fn size_line(stat: &Stat) -> String {
    let mut line = tf!("Сообщений: {}, файлов: {}", "Messages: {}, files: {}", stat.messages, stat.files);
    if stat.bytes > 0 {
        line.push_str(&format!(" ({})", fmt_size(stat.bytes)));
    }
    if stat.skipped > 0 {
        line.push_str(&tf!(", пропущено: {}", ", skipped: {}", stat.skipped));
    }
    if stat.old_missed {
        line.push_str(tr(". Старая переписка группы (до преобразования) недоступна и в экспорт не вошла", ". The history of the old group (before the upgrade) is unavailable and is not included"));
    }
    line
}

fn now_line(now: &Now) -> String {
    match now {
        Now::Messages => tr("Читаем сообщения…", "Reading messages…").into(),
        Now::File { name, percent } => tf!("Скачиваем {name}: {percent}%", "Downloading {name}: {percent}%"),
        Now::Waiting { seconds } => tf!("Telegram просит подождать: {seconds} с", "Telegram asks to wait: {seconds} s"),
        Now::Rendering => tr("Собираем страницы…", "Building the pages…").into(),
    }
}

fn text_block(text: String) -> Div {
    div().w_full().text_center().child(text)
}

impl Cielgram {
    fn export_request(&mut self, request: Request) {
        let _ = self.tg.cmds.send(Cmd::Export(request));
    }

    /// Пункт меню чата.
    pub(super) fn export_menu_item(&self, chat: i64, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("chat-export")
            .px_4()
            .py_2()
            .cursor_pointer()
            .text_color(c(theme::FG))
            .hover(|s| s.bg(c(theme::DIALOG_OVER)))
            .child(tr("Экспорт чата", "Export chat"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.chat_menu = None;
                this.open_export(chat, cx);
            }))
    }

    pub(super) fn open_export(&mut self, chat: i64, cx: &mut Context<Self>) {
        let Some(ch) = self.chats.iter().find(|c| c.id == chat) else { return };
        let title = crate::privacy::chat_name(crate::privacy::on(), ch);
        self.export.error = None;
        if let Some(job) = &mut self.export.job {
            // Идущую выгрузку не выбрасываем: показываем её.
            if matches!(job.state, State::Running(_)) {
                job.shown = true;
                if job.chat != chat {
                    self.export.error = Some(tr("Сначала дождитесь этого экспорта или отмените его.", "Wait for this export to finish or cancel it first.").into());
                }
                cx.notify();
                return;
            }
        }
        let form = Form {
            allowed: None,
            unfinished: None,
            by_dates: false,
            photos: true,
            videos: true,
            voice: true,
            files: true,
            stickers: true,
            limit: 1,
            html: true,
            json: false,
            folder: default_folder(),
        };
        self.export.job = Some(Job { chat, title, state: State::Setup(form), shown: true });
        self.export_request(Request::Check { chat });
        cx.notify();
    }

    pub(super) fn export_event(&mut self, reply: Reply, cx: &mut Context<Self>) {
        let Some(job) = &mut self.export.job else { return };
        let chat = match &reply {
            Reply::Checked { chat, .. } | Reply::Progress { chat, .. } | Reply::Done { chat, .. } | Reply::Stopped { chat, .. } | Reply::Failed { chat, .. } => *chat,
        };
        if chat != job.chat {
            return;
        }
        match reply {
            Reply::Checked { allowed, unfinished, .. } => {
                if let State::Setup(form) = &mut job.state {
                    (form.allowed, form.unfinished) = (Some(allowed), unfinished);
                }
            }
            Reply::Progress { stat, .. } => job.state = State::Running(stat),
            Reply::Done { dir, stat, .. } => (job.state, job.shown) = (State::Done(dir, stat), true),
            Reply::Stopped { dir, .. } => job.state = State::Stopped(dir),
            Reply::Failed { error, .. } => (job.state, job.shown) = (State::Failed(error), true),
        }
        cx.notify();
    }

    fn form_mut(&mut self) -> Option<&mut Form> {
        match &mut self.export.job.as_mut()?.state {
            State::Setup(form) => Some(form),
            _ => None,
        }
    }

    fn start_export(&mut self, cx: &mut Context<Self>) {
        let offset = local_offset_secs();
        let from = self.export.from.read(cx).value().trim().to_string();
        let to = self.export.to.read(cx).value().trim().to_string();
        let Some(job) = &self.export.job else { return };
        let State::Setup(form) = &job.state else { return };
        let day = |text: &str| if text.is_empty() { Ok(None) } else { parse_day(text, offset).map(Some).ok_or(()) };
        let range = if form.by_dates { day(&from).and_then(|f| Ok((f, day(&to)?.map(|t| t + 86400)))) } else { Ok((None, None)) };
        let problem = match range {
            Err(()) => Some(tr("Дата пишется как 05.03.2026", "Write the date as 05.03.2026")),
            Ok((Some(a), Some(b))) if a >= b => Some(tr("Начало позже конца", "The start is after the end")),
            _ if !form.html && !form.json => Some(tr("Выберите HTML или JSON", "Pick HTML or JSON")),
            _ => None,
        };
        if let Some(problem) = problem {
            self.export.error = Some(problem.into());
            cx.notify();
            return;
        }
        let (from, to) = range.unwrap_or_default();
        let options = Options {
            chat: job.chat,
            title: job.title.clone(),
            from,
            to,
            photos: form.photos,
            videos: form.videos,
            voice: form.voice,
            files: form.files,
            stickers: form.stickers,
            max_file: LIMITS[form.limit],
            html: form.html,
            json: form.json,
            parent: form.folder.clone(),
        };
        self.export.error = None;
        if let Some(job) = &mut self.export.job {
            job.state = State::Running(Stat::default());
        }
        self.export_request(Request::Start(options));
        cx.notify();
    }

    fn pick_export_folder(&mut self, cx: &mut Context<Self>) {
        let paths = crate::desktop::pick(cx, PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr("Выбрать папку", "Choose a folder").into()),
        });
        cx.spawn(async move |this, cx| {
            let Some(mut paths) = paths.await else { return };
            this.update(cx, |this, cx| {
                if let (Some(form), Some(path)) = (this.form_mut(), paths.pop()) {
                    form.folder = path;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn close_export(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = &mut self.export.job {
            if matches!(job.state, State::Running(_)) {
                job.shown = false;
            } else {
                self.export.job = None;
            }
        }
        self.export.error = None;
        cx.notify();
    }

    fn switch_row(&self, id: &'static str, label: &str, on: bool, flip: fn(&mut Form), cx: &mut Context<Self>) -> AnyElement {
        mac::row()
            .id(id)
            .min_h(px(36.))
            .py_1()
            .cursor_pointer()
            .child(div().flex_1().child(label.to_string()))
            .child(mac::switch(on))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(form) = this.form_mut() {
                    flip(form);
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    fn export_form(&self, form: &Form, mut card: Div, cx: &mut Context<Self>) -> Div {
        if let Some(_) = &form.unfinished {
            return card
                .child(text_block(tr("Прошлый экспорт этого чата не закончен.", "The last export of this chat is unfinished.").into()))
                .child(mac::primary("export-resume", tr("Продолжить", "Continue")).on_click(cx.listener(|this, _, _, cx| {
                    let Some(job) = &mut this.export.job else { return };
                    let chat = job.chat;
                    job.state = State::Running(Stat::default());
                    this.export_request(Request::Resume { chat });
                    cx.notify();
                })))
                .child(mac::link("export-discard", tr("Начать заново", "Start over")).on_click(cx.listener(|this, _, _, cx| {
                    let Some(chat) = this.export.job.as_ref().map(|j| j.chat) else { return };
                    if let Some(form) = this.form_mut() {
                        form.unfinished = None;
                    }
                    this.export_request(Request::Discard { chat });
                    cx.notify();
                })));
        }
        let period = |id: &'static str, label: &str, value: bool, cx: &mut Context<Self>| {
            mac::segment(id, label, form.by_dates == value).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(form) = this.form_mut() {
                    form.by_dates = value;
                    cx.notify();
                }
            }))
        };
        card = card.child(mac::segments().child(period("export-all", tr("Весь чат", "Whole chat"), false, cx)).child(period("export-dates", tr("За даты", "Date range"), true, cx)));
        if form.by_dates {
            card = card.child(div().flex().gap_2().child(mac::field(&self.export.from).flex_1()).child(mac::field(&self.export.to).flex_1()));
        }
        let what = vec![
            self.switch_row("export-photos", tr("Фото", "Photos"), form.photos, |f| f.photos = !f.photos, cx),
            self.switch_row("export-videos", tr("Видео и GIF", "Videos and GIFs"), form.videos, |f| f.videos = !f.videos, cx),
            self.switch_row("export-voice", tr("Голосовые", "Voice messages"), form.voice, |f| f.voice = !f.voice, cx),
            self.switch_row("export-files", tr("Файлы и музыка", "Files and music"), form.files, |f| f.files = !f.files, cx),
            self.switch_row("export-stickers", tr("Стикеры", "Stickers"), form.stickers, |f| f.stickers = !f.stickers, cx),
        ];
        let mut limits = mac::segments();
        for (i, (id, label)) in [("export-10", tr("10 МБ", "10 MB")), ("export-50", tr("50 МБ", "50 MB")), ("export-200", tr("200 МБ", "200 MB")), ("export-any", tr("Любой", "Any"))].into_iter().enumerate() {
            limits = limits.child(mac::segment(id, label, form.limit == i).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(form) = this.form_mut() {
                    form.limit = i;
                    cx.notify();
                }
            })));
        }
        let formats = vec![
            self.switch_row("export-html", tr("HTML, читать в браузере", "HTML, to read in a browser"), form.html, |f| f.html = !f.html, cx),
            self.switch_row("export-json", tr("JSON, для программ", "JSON, for programs"), form.json, |f| f.json = !f.json, cx),
        ];
        // В режиме стримера путь не показываем: в нём имя пользователя.
        let folder = if crate::privacy::on() { tr("выбрана", "chosen").to_string() } else { form.folder.to_string_lossy().into_owned() };
        card.child(mac::card(what))
            .child(mac::note(tr("Размер одного файла не больше", "Each file no larger than")))
            .child(limits)
            .child(mac::card(formats))
            .child(mac::card(vec![mac::row()
                .id("export-folder")
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.pick_export_folder(cx)))
                .child(div().flex_none().child(tr("Папка", "Folder")))
                .child(div().flex_1().min_w_0().truncate().text_sm().text_color(c(theme::SUB)).child(folder))
                .child(mac::icon(IconName::ChevronRight, 15., theme::SUB))
                .into_any_element()]))
            .child(mac::primary("export-start", tr("Экспортировать", "Export")).on_click(cx.listener(|this, _, _, cx| this.start_export(cx))))
    }

    pub(super) fn export_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // Лист гаснет по последнему виду; капсула с ходом выгрузки — отдельно.
        let now = self.export.job.clone().filter(|j| j.shown);
        let sheet = self.motion.export.sample("export-sheet", now, theme::BOX, window, cx);
        let sheet = sheet.map(|(job, shown, open)| motion::layer(self.export_sheet(&job, shown, cx), open));
        self.export_pill(cx).into_iter().chain(sheet).collect()
    }

    fn export_pill(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let job = self.export.job.as_ref().filter(|j| !j.shown)?;
            let State::Running(stat) = &job.state else { return None };
            let text = tf!("Экспорт: {}", "Export: {}", stat.messages);
            let pill = mac::capsule()
                .id("export-pill")
                .px_3()
                .py_1()
                .text_sm()
                .cursor_pointer()
                .occlude()
                .child(text)
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(job) = &mut this.export.job {
                        job.shown = true;
                        cx.notify();
                    }
                }));
        Some(deferred(div().absolute().top(px(68.)).right(px(16.)).child(pill)).with_priority(5).into_any_element())
    }

    fn export_sheet(&self, job: &Job, shown: f32, cx: &mut Context<Self>) -> AnyElement {
        let close = mac::icon_button("export-close", IconName::Close).on_click(cx.listener(|this, _, _, cx| this.close_export(cx)));
        let mut card = mac::sheet(400.)
            .child(mac::sheet_header(tr("Экспорт чата", "Export chat"), close))
            .child(div().w_full().text_center().truncate().text_sm().text_color(c(theme::SUB)).child(job.title.clone()));
        card = match &job.state {
            State::Setup(form) => match form.allowed {
                None => card.child(text_block(tr("Проверяем…", "Checking…").into())),
                Some(false) => card.child(text_block(tr("Здесь запрещено сохранять содержимое, поэтому экспорт недоступен.", "Saving content is not allowed here, so export is not available.").into())),
                Some(true) => self.export_form(form, card, cx),
            },
            State::Running(stat) => card
                .child(text_block(now_line(&stat.now)))
                .child(mac::note(&size_line(stat)))
                .child(mac::primary("export-hide", tr("Свернуть", "Hide")).on_click(cx.listener(|this, _, _, cx| this.close_export(cx))))
                .child(mac::link("export-cancel", tr("Отменить", "Cancel")).on_click(cx.listener(|this, _, _, _| this.export_request(Request::Cancel)))),
            State::Done(dir, stat) => {
                let dir = dir.clone();
                card.child(text_block(tr("Готово", "Done").into()))
                    .child(mac::note(&size_line(stat)))
                    .child(mac::primary("export-open", tr("Открыть папку", "Open folder")).on_click(cx.listener(move |_, _, _, _| open_path(&dir))))
            }
            State::Stopped(dir) => {
                let dir = dir.clone();
                let chat = job.chat;
                card.child(text_block(tr("Остановлено. Можно продолжить с того же места.", "Stopped. You can continue from the same place.").into()))
                    .child(mac::primary("export-continue", tr("Продолжить", "Continue")).on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(job) = &mut this.export.job {
                            job.state = State::Running(Stat::default());
                        }
                        this.export_request(Request::Resume { chat });
                        cx.notify();
                    })))
                    .child(mac::link("export-open-part", tr("Открыть папку", "Open folder")).on_click(cx.listener(move |_, _, _, _| open_path(&dir))))
            }
            State::Failed(error) => card.child(text_block(error.clone()).text_color(c(theme::RED))),
        };
        card = card.when_some(self.export.error.clone(), |d, e| d.child(div().text_sm().text_color(c(theme::RED)).child(e)));
        // Лист выше окна не помещается целиком: прокручиваем.
        let card = div().id("export-scroll").max_h_full().overflow_y_scroll().py_2().child(card);
        deferred(mac::overlay_at(card, shown)).with_priority(8).into_any_element()
    }
}
