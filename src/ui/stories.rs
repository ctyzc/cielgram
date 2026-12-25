//! Истории в окне: ряд над списком чатов, кольца вокруг аватаров и просмотр.

use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};

use gpui_kit::{
    component::input::{Input, InputEvent, InputState},
    prelude::FluentBuilder as _,
    *,
};

use super::{Cielgram, mac, motion, story_post};
use crate::{
    lang::tr,
    model::Cmd,
    photo, privacy, settings,
    stories::{self, PHOTO_SECONDS, Person, Reply, Request},
    theme::{self, c},
    video,
};

/// Высота ряда над списком.
pub(super) const ROW: f32 = 84.;
/// Щелчок короче этого листает, дольше — только пауза.
const TAP: Duration = Duration::from_millis(250);
const REACTIONS: [&str; 6] = ["❤️", "🔥", "👍", "😂", "😮", "😢"];
/// Кольцо непросмотренных: сверху и снизу.
const RING: (u32, u32) = (0x34c76f, 0x3da1fd);
const RING_SEEN: u32 = 0x4a4a4a;

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn ago(date: i64) -> String {
    if now() - date >= 86400 {
        return crate::model::fmt_date(date);
    }
    let minutes = (now() - date).max(0) / 60;
    match minutes {
        0 => tr("только что", "just now").to_string(),
        1..60 => tf!("{minutes} мин назад", "{minutes} min ago"),
        _ => tf!("{} ч назад", "{} h ago", minutes / 60),
    }
}

/// Открытый просмотр.
struct Viewer {
    at: (i64, i32),
    /// Сколько уже показано.
    shown: Duration,
    /// Когда отсчёт двигали в последний раз.
    last: Instant,
    /// Зажата кнопка мыши: с какого времени.
    held: Option<Instant>,
    paused: bool,
    /// Об этой истории уже сообщили.
    reported: bool,
    video: Option<video::Viewer>,
    /// Декодеры открываются в фоне.
    opening: bool,
    /// Открыта из профиля, а не из ряда.
    posted: bool,
    /// Крупная картинка, которую держим, пока смотрим.
    loaded: Option<photo::Key>,
    note: Option<String>,
    /// Нажали «Удалить»: ждём подтверждения.
    deleting: bool,
}

impl Viewer {
    fn new(at: (i64, i32), posted: bool) -> Self {
        Self { posted, at, shown: Duration::ZERO, last: Instant::now(), held: None, paused: false, reported: false, video: None, opening: false, loaded: None, note: None, deleting: false }
    }
}

pub(super) struct Stories {
    /// Окно «Новая история».
    pub(super) post: story_post::Post,
    /// Свой номер.
    own: Option<i64>,
    people: Vec<Person>,
    /// Опубликованные в открытом профиле, от новых к старым.
    profile: Option<Person>,
    total: i32,
    /// Следующая страница уже запрошена.
    more_asked: bool,
    thumbs: HashMap<(i64, i32), PathBuf>,
    files: HashMap<(i64, i32), PathBuf>,
    failed: HashMap<(i64, i32), String>,
    viewer: Option<Viewer>,
    /// Меню «скрыть» у человека в ряду.
    menu: Option<(i64, Point<Pixels>)>,
    /// Прокрутка списка чатов: по ней ряд сворачивается в шапку.
    pub scroll: ScrollHandle,
    /// Стоит ли ряд историй над списком чатов (сдвигает строки вниз).
    pub row_shown: bool,
    focus: FocusHandle,
    reply: Entity<InputState>,
    asked: bool,
    /// Номер открытого просмотра: по нему останавливается старый таймер.
    run: u64,
}

impl Stories {
    pub fn new(window: &mut Window, cx: &mut Context<Cielgram>) -> Self {
        let reply = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Ответить на историю…", "Reply to the story…")));
        cx.subscribe_in(&reply, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.story_reply(window, cx);
            }
        })
        .detach();
        Self {
            post: story_post::Post::new(window, cx),
            own: None,
            people: Vec::new(),
            profile: None,
            total: 0,
            more_asked: false,
            thumbs: HashMap::new(),
            files: HashMap::new(),
            failed: HashMap::new(),
            viewer: None,
            menu: None,
            scroll: ScrollHandle::new(),
            row_shown: false,
            focus: cx.focus_handle(),
            reply,
            asked: false,
            run: 0,
        }
    }

    pub fn open(&self) -> bool {
        self.viewer.is_some()
    }

    fn person(&self, id: i64) -> Option<&Person> {
        self.people.iter().find(|p| p.id == id)
    }

    /// По чему листает открытый просмотр.
    fn list(&self) -> &[Person] {
        match &self.viewer {
            Some(v) if v.posted => self.profile.as_slice(),
            _ => &self.people,
        }
    }

    pub fn any_hidden(&self) -> bool {
        allowed() && self.people.iter().any(|p| p.hidden)
    }

    /// Профиль закрыт: в следующий раз спросим заново.
    pub fn profile_closed(&mut self) {
        if !self.viewer.as_ref().is_some_and(|v| v.posted) {
            self.profile = None;
        }
    }
}

/// Показывать ли истории вообще: выключены настройкой или прячутся режимом стримера.
fn allowed() -> bool {
    settings::stories() && !privacy::on()
}

/// Аватар в кольце. Пустое место между кольцом и фото — цвета подложки.
fn ringed(id: i64, name: &str, picture: Option<PathBuf>, size: f32, unseen: bool, backdrop: u32) -> Div {
    let radius = crate::extras::avatar_shape().radius(size);
    let inner = size - 4.;
    div()
        .size(px(size))
        .flex_none()
        .rounded(px(radius))
        .flex()
        .items_center()
        .justify_center()
        .map(|d| {
            if unseen {
                d.bg(linear_gradient(180., linear_color_stop(c(RING.0), 0.), linear_color_stop(c(RING.1), 1.)))
            } else {
                d.bg(c(RING_SEEN))
            }
        })
        .child(
            div()
                .size(px(inner))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(crate::extras::avatar_shape().radius(inner)))
                .bg(c(backdrop))
                .child(mac::avatar(id, name, picture, size - 8.)),
        )
}

impl Cielgram {
    /// Просит истории, когда они нужны впервые.
    pub(super) fn stories_fetch(&mut self) {
        if settings::stories() && !self.stories.asked {
            self.stories.asked = true;
            self.story_send(Request::Fetch);
        }
    }

    fn story_send(&self, request: Request) {
        let _ = self.tg.cmds.send(Cmd::Stories(request));
    }

    pub(super) fn story_event(&mut self, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        match reply {
            Reply::All(people) => {
                self.stories.people = people;
                stories::arrange(&mut self.stories.people, now());
            }
            Reply::Peer(mut person) => {
                if let Some(old) = self.stories.person(person.id) {
                    person.hidden = old.hidden;
                }
                self.stories.people.retain(|p| p.id != person.id);
                self.stories.people.push(person);
                stories::arrange(&mut self.stories.people, now());
            }
            Reply::Posted { peer, before, total, stories } => {
                if let Some(p) = self.stories.profile.as_mut().filter(|p| p.id == peer && before == p.stories.last().map_or(0, |s| s.id)) {
                    let ids: Vec<i32> = stories.iter().map(|s| s.id).collect();
                    // Пустая страница: дальше ничего нет, что бы ни говорил счётчик.
                    self.stories.total = if ids.is_empty() { p.stories.len() as i32 } else { total };
                    self.stories.more_asked = false;
                    p.stories.extend(stories);
                    if !ids.is_empty() {
                        self.story_send(Request::Thumbs { peer, ids });
                    }
                }
            }
            Reply::Own { peer } => self.stories.own = Some(peer),
            Reply::Picked(path) => self.story_file(path, window, cx),
            Reply::Published => {
                self.story_published(Ok(()), window, cx);
                // Профиль с новой историей перечитается при следующем показе.
                self.stories.profile_closed();
            }
            Reply::PublishFailed(error) => self.story_published(Err(error), window, cx),
            Reply::Deleted { id } => {
                let own = self.stories.own;
                for p in self.stories.people.iter_mut().filter(|p| p.me).chain(self.stories.profile.iter_mut().filter(|p| Some(p.id) == own)) {
                    let before = p.stories.len();
                    p.stories.retain(|s| s.id != id);
                    if p.stories.len() < before && Some(p.id) == own {
                        self.stories.total = (self.stories.total - 1).max(0);
                    }
                }
                stories::arrange(&mut self.stories.people, now());
            }
            Reply::Thumb { peer, id, path } => {
                self.stories.thumbs.insert((peer, id), path);
            }
            Reply::Avatar { peer, path } => {
                if let Some(p) = self.stories.people.iter_mut().find(|p| p.id == peer) {
                    p.avatar = Some(path);
                }
            }
            Reply::Changed { peer } => {
                if settings::stories() {
                    self.story_send(Request::Peer { peer });
                }
            }
            Reply::Read { peer, max_id } => {
                if let Some(p) = self.stories.people.iter_mut().find(|p| p.id == peer) {
                    p.read = p.read.max(max_id);
                }
            }
            Reply::Ready { peer, story, path } => {
                let key = (peer, story.id);
                self.stories.failed.remove(&key);
                self.stories.files.insert(key, path);
                for p in self.stories.people.iter_mut().chain(&mut self.stories.profile).filter(|p| p.id == peer) {
                    if let Some(s) = p.stories.iter_mut().find(|s| s.id == story.id) {
                        *s = story.clone();
                    }
                }
            }
            Reply::Failed { peer, id, error } => {
                self.stories.failed.insert((peer, id), error);
            }
            Reply::Error(error) => match &mut self.stories.viewer {
                Some(v) => v.note = Some(tf!("Не отправлено: {error}", "Not sent: {error}")),
                None => self.error = Some(error),
            },
            Reply::Sent { peer } => {
                if let Some(v) = self.stories.viewer.as_mut().filter(|v| v.at.0 == peer) {
                    v.note = Some(tr("Ответ отправлен", "Reply sent").into());
                }
            }
        }
        // Пока смотрели, историю удалили.
        let gone = self.stories.viewer.as_ref().is_some_and(|v| {
            !self.stories.list().iter().any(|p| p.id == v.at.0 && p.stories.iter().any(|s| s.id == v.at.1))
        });
        if gone {
            self.close_story(window, cx);
        }
        cx.notify();
    }

    pub(super) fn open_stories(&mut self, peer: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.stories.person(peer).and_then(Person::start) else { return };
        self.start_viewer((peer, id), false, window, cx);
    }

    fn start_viewer(&mut self, at: (i64, i32), posted: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        self.stories.menu = None;
        self.audio.stop();
        self.stop_circle(cx);
        self.sync_audio(cx);
        self.close_video(cx);
        window.focus(&self.stories.focus, cx);
        self.release_story(window, cx);
        self.stories.viewer = Some(Viewer::new(at, posted));
        self.show_story(at, window, cx);
        self.story_clock(window, cx);
    }

    /// Переходит к истории: старое видео и картинка отпускаются, нужное просится заранее.
    fn show_story(&mut self, at: (i64, i32), window: &mut Window, cx: &mut Context<Self>) {
        let posted = self.stories.viewer.as_ref().is_some_and(|v| v.posted);
        self.release_story(window, cx);
        self.stories.viewer = Some(Viewer::new(at, posted));
        self.stories.failed.remove(&at);
        for request in stories::preload(self.stories.list(), at) {
            let Request::Media { peer, id } = request else { continue };
            if !self.stories.files.get(&(peer, id)).is_some_and(|p| p.exists()) {
                self.story_send(request);
            }
        }
        self.stories.reply.update(cx, |s, cx| s.set_value("", window, cx));
        window.focus(&self.stories.focus, cx);
        cx.notify();
    }

    fn release_story(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut v) = self.stories.viewer.take() else { return };
        if let Some(image) = v.video.take().and_then(|mut v| v.take_image()) {
            cx.drop_image(image, Some(window));
        }
        if let Some(key) = v.loaded.take() {
            photo::release(&key, window, cx);
        }
    }

    pub(super) fn close_story(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.release_story(window, cx);
        self.stories.run += 1;
        // Порядок в ряду обновляется после просмотра, а не под рукой.
        stories::arrange(&mut self.stories.people, now());
        cx.notify();
    }

    fn story_step(&mut self, by: isize, person: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.stories.viewer.as_ref().map(|v| v.at) else { return };
        let next = if person { stories::step_person(self.stories.list(), at.0, by) } else { stories::step(self.stories.list(), at, by) };
        match next {
            Some(next) => self.show_story(next, window, cx),
            None if by > 0 => self.close_story(window, cx),
            // Назад с самой первой: начинаем её заново.
            None => self.show_story(at, window, cx),
        }
    }

    fn story_clock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stories.run += 1;
        let run = self.stories.run;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(30)).await;
                let more = this.update_in(cx, |this, window, cx| {
                    if this.stories.run != run || !this.stories.open() {
                        return false;
                    }
                    this.story_tick(window, cx);
                    true
                });
                if !more.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    fn story_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !allowed() {
            self.close_story(window, cx);
            return;
        }
        // Окно не на виду — никто не смотрит: не листаем и не отмечаем.
        let active = window.is_window_active() || std::env::var_os("CIEL_DEMO").is_some();
        let typing = self.stories.reply.read(cx).focus_handle(cx).is_focused(window) || !self.stories.reply.read(cx).value().is_empty();
        let Some(v) = &mut self.stories.viewer else { return };
        let step = v.last.elapsed();
        v.last = Instant::now();
        let stopped = !active || typing || v.paused || v.held.is_some();
        let path = self.stories.files.get(&v.at).cloned();
        let Some(path) = path else { return };
        let is_video = path.extension().is_some_and(|e| e == "mp4");
        let mut finished = false;
        let visible = if is_video {
            match &mut v.video {
                Some(video) => {
                    video.set_paused(stopped);
                    if let Some(old) = video.tick() {
                        cx.drop_image(old, Some(window));
                    }
                    finished = video.finished();
                    video.frame().is_some()
                }
                None => {
                    if !v.opening && !stopped {
                        v.opening = true;
                        let at = v.at;
                        cx.spawn_in(window, async move |this, cx| {
                            let file = path.clone();
                            let session = cx.background_executor().spawn(async move { video::open(&file, Duration::ZERO) }).await;
                            this.update(cx, |this, _| {
                                let Some(v) = this.stories.viewer.as_mut().filter(|v| v.at == at) else { return };
                                match session {
                                    Ok(session) => {
                                        let mut video = video::Viewer::new(path, Duration::ZERO);
                                        video.start(session);
                                        v.video = Some(video);
                                    }
                                    Err(e) => {
                                        this.stories.failed.insert(at, e.to_string());
                                    }
                                }
                            })
                            .ok();
                        })
                        .detach();
                    }
                    false
                }
            }
        } else {
            let ready = v.loaded.is_some();
            if ready && !stopped {
                v.shown += step.min(Duration::from_millis(100));
                finished = v.shown.as_secs_f32() >= PHOTO_SECONDS;
            }
            ready
        };
        // Отметка только о том, что действительно на экране перед человеком.
        if visible && active && !v.reported {
            v.reported = true;
            let (peer, id) = v.at;
            if v.posted {
                if let Some(p) = self.stories.profile.as_ref().filter(|p| stories::may_report(settings::ghost(), p.me)) {
                    // Ещё не истёкшая отмечается и как обычная.
                    if p.stories.iter().any(|s| s.id == id && s.expires > now()) {
                        self.story_send(Request::Seen { peer, id });
                    }
                    self.story_send(Request::Viewed { peer, id });
                }
            } else if let Some(p) = self.stories.people.iter_mut().find(|p| p.id == peer) {
                // Локально кольцо гаснет и в режиме призрака.
                p.read = p.read.max(id);
                if stories::may_report(settings::ghost(), p.me) {
                    self.story_send(Request::Seen { peer, id });
                }
            }
        }
        if finished {
            self.story_step(1, false, window, cx);
        }
        cx.notify();
    }

    /// Клавиши, пока открыт просмотр.
    pub(super) fn story_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let typing = self.stories.reply.read(cx).focus_handle(cx).is_focused(window);
        match key.key.as_str() {
            "escape" if typing => {
                self.stories.reply.update(cx, |s, cx| s.set_value("", window, cx));
                window.focus(&self.stories.focus, cx);
            }
            "escape" => self.close_story(window, cx),
            _ if typing => {}
            "left" => self.story_step(-1, false, window, cx),
            "right" => self.story_step(1, false, window, cx),
            "up" => self.story_step(-1, true, window, cx),
            "down" => self.story_step(1, true, window, cx),
            "space" => {
                if let Some(v) = &mut self.stories.viewer {
                    v.paused = !v.paused;
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn story_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.stories.reply.read(cx).value().trim().to_string();
        let Some((peer, id)) = self.stories.viewer.as_ref().map(|v| v.at) else { return };
        if text.is_empty() {
            return;
        }
        self.story_send(Request::Reply { peer, id, text });
        self.stories.reply.update(cx, |s, cx| s.set_value("", window, cx));
        window.focus(&self.stories.focus, cx);
    }

    fn story_react(&mut self, emoji: &'static str, cx: &mut Context<Self>) {
        let Some((peer, id)) = self.stories.viewer.as_ref().map(|v| v.at) else { return };
        let shown = self.stories.list().iter().find(|p| p.id == peer).and_then(|p| p.stories.iter().find(|s| s.id == id));
        let Some(current) = shown.map(|s| s.reaction.clone()) else { return };
        let emoji = (current.as_deref() != Some(emoji)).then(|| emoji.to_string());
        for p in self.stories.people.iter_mut().chain(&mut self.stories.profile).filter(|p| p.id == peer) {
            if let Some(s) = p.stories.iter_mut().find(|s| s.id == id) {
                s.reaction = emoji.clone();
            }
        }
        self.story_send(Request::React { peer, id, emoji });
        cx.notify();
    }

    /// Первое нажатие просит подтверждения, второе удаляет.
    fn delete_story(&mut self, cx: &mut Context<Self>) {
        let Some(v) = &mut self.stories.viewer else { return };
        if !v.deleting {
            // Пока решают, история не листается.
            (v.deleting, v.paused) = (true, true);
        } else {
            let id = v.at.1;
            self.story_send(Request::Delete { id });
        }
        cx.notify();
    }

    fn hide_stories(&mut self, peer: i64, hidden: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.story_send(Request::Hide { peer, hidden });
        self.stories.menu = None;
        if self.stories.viewer.as_ref().is_some_and(|v| v.at.0 == peer) {
            self.close_story(window, cx);
        }
        if let Some(p) = self.stories.people.iter_mut().find(|p| p.id == peer) {
            p.hidden = hidden;
        }
        stories::arrange(&mut self.stories.people, now());
        cx.notify();
    }

    /// Аватар в списке чатов: с кольцом, если у человека есть истории; щелчок по нему открывает их.
    pub(super) fn chat_avatar(&self, id: i64, name: &str, picture: Option<PathBuf>, backdrop: u32, cx: &mut Context<Self>) -> AnyElement {
        // Кольца скрытых видны только в архиве.
        let archive = self.folder == super::ARCHIVE;
        let size = crate::extras::density().row().1;
        match self.stories.person(id).filter(|p| allowed() && !p.me && (archive || !p.hidden)) {
            Some(p) => ringed(id, name, picture, size, p.unseen(), backdrop)
                .id(("story-chat", id as usize))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_stories(id, window, cx);
                }))
                .into_any_element(),
            None => mac::avatar(id, name, picture, size).into_any_element(),
        }
    }

    /// Ряд над списком чатов.
    pub(super) fn story_row(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        // В архиве ряд показывает скрытых.
        let hidden = self.folder == super::ARCHIVE;
        if !allowed() || !self.stories.people.iter().any(|p| p.hidden == hidden) {
            return None;
        }
        let items = self.stories.people.iter().filter(|p| p.hidden == hidden).map(|p| {
            let id = p.id;
            let name = if p.me { tr("Моя история", "My story").to_string() } else { p.name.clone() };
            let picture = p.avatar.clone().or_else(|| self.avatars.get(&id).cloned());
            div()
                .id(("story", id as usize))
                .w(px(64.))
                .flex_none()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| this.open_stories(id, window, cx)))
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    if !this.stories.person(id).is_some_and(|p| p.me) {
                        this.stories.menu = Some((id, ev.position));
                        cx.notify();
                    }
                }))
                .child(ringed(id, &p.name, picture, 50., p.unseen(), theme::PANEL))
                .child(
                    div()
                        .w_full()
                        .truncate()
                        .text_center()
                        .text_xs()
                        .text_color(c(if p.unseen() { theme::FG } else { theme::SUB }))
                        .child(name),
                )
        });
        Some(div().id("story-row").flex_none().h(px(ROW)).px_2().pt_1().flex().gap_1().overflow_x_scroll().children(items))
    }

    /// Свёрнутый ряд в шапке: появляется, когда настоящий уехал вверх.
    pub(super) fn story_stack(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !allowed() || f32::from(self.stories.scroll.offset().y) > -ROW * 0.6 {
            return None;
        }
        let hidden = self.folder == super::ARCHIVE;
        let first = self.stories.people.iter().find(|p| p.hidden == hidden)?.id;
        let faces = self.stories.people.iter().filter(|p| p.hidden == hidden).take(3).enumerate().map(|(i, p)| {
            let picture = p.avatar.clone().or_else(|| self.avatars.get(&p.id).cloned());
            div().when(i > 0, |d| d.ml(px(-9.))).child(ringed(p.id, &p.name, picture, 26., p.unseen(), theme::PANEL))
        });
        Some(
            div()
                .id("story-stack")
                .flex()
                .cursor_pointer()
                // Иначе область перетаскивания окна забирает щелчок себе.
                .occlude()
                .on_click(cx.listener(move |this, _, window, cx| this.open_stories(first, window, cx)))
                .children(faces),
        )
    }

    /// Истории, опубликованные в профиле: плитки в три ряда шириной.
    pub(super) fn posted_section(&mut self, chat: i64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let kind = self.chats.iter().find(|c| c.id == chat).map(|c| c.kind);
        if !allowed() || matches!(kind, Some(crate::model::ChatKind::Bot)) {
            return Vec::new();
        }
        if self.stories.profile.as_ref().is_none_or(|p| p.id != chat) {
            let name = self.chats.iter().find(|c| c.id == chat).map(|c| c.name.clone()).unwrap_or_default();
            let me = self.stories.own == Some(chat);
            let avatar = self.avatars.get(&chat).cloned();
            self.stories.profile = Some(Person { id: chat, name, me, avatar, ..Default::default() });
            self.stories.total = 0;
            self.stories.more_asked = false;
            self.story_send(Request::Posted { peer: chat, before: 0 });
        }
        let Some(person) = self.stories.profile.as_ref().filter(|p| !p.stories.is_empty()) else { return Vec::new() };
        let tiles = person.stories.iter().map(|s| {
            let (id, video) = (s.id, s.video);
            let picture = self.stories.thumbs.get(&(chat, id)).cloned();
            div()
                .id(("posted", id as usize))
                .relative()
                .w(px(96.))
                .h(px(160.))
                .rounded(px(10.))
                .overflow_hidden()
                .bg(c(theme::DIALOG_OVER))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.audio.stop();
                    this.stop_circle(cx);
                    this.start_viewer((chat, id), true, window, cx);
                }))
                .children(picture.map(|p| img(crate::photo::file(p)).w(px(96.)).h(px(160.)).object_fit(ObjectFit::Cover)))
                .children(video.then(|| div().absolute().right(px(6.)).bottom(px(4.)).text_xs().text_color(hsla(0., 0., 1., 0.95)).child("▶")))
        });
        let more = (person.stories.len() as i32) < self.stories.total;
        let before = person.stories.last().map_or(0, |s| s.id);
        let mut out = vec![
            mac::section_title(tr("Истории", "Stories")).into_any_element(),
            div().flex().flex_wrap().gap_1().children(tiles).into_any_element(),
        ];
        if more {
            out.push(
                mac::link("posted-more", tr("Показать ещё", "Show more"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.stories.more_asked {
                            this.stories.more_asked = true;
                            this.story_send(Request::Posted { peer: chat, before });
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        out
    }

    pub(super) fn story_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, pos) = self.stories.menu?;
        let person = self.stories.person(id)?;
        let (name, hidden) = (person.name.clone(), person.hidden);
        let text = if hidden { tf!("Вернуть истории: {name}", "Unhide stories: {name}") } else { tf!("Скрыть истории: {name}", "Hide stories: {name}") };
        Some(
            deferred(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                        this.stories.menu = None;
                        cx.notify();
                    }))
                    .child(
                        anchored().position(pos).snap_to_window().child(motion::enter(
                            div()
                                .id("story-hide")
                                .px_3()
                                .py_2()
                                .rounded(px(theme::R_BOX))
                                .bg(c(theme::PANEL))
                                .border_1()
                                .border_color(c(theme::BORDER))
                                .text_sm()
                                .cursor_pointer()
                                .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                                .occlude()
                                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.hide_stories(id, !hidden, window, cx);
                                }))
                                .child(text),
                            "story-menu",
                            theme::MENU,
                            |el, t| el.opacity(t),
                        )),
                    ),
            )
            .with_priority(10)
            .into_any_element(),
        )
    }

    pub(super) fn story_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.stories.viewer.as_ref()?.at;
        let posted = self.stories.viewer.as_ref()?.posted;
        let person = self.stories.list().iter().find(|p| p.id == at.0)?.clone();
        let index = person.stories.iter().position(|s| s.id == at.1)?;
        let story = person.stories[index].clone();

        let view = window.viewport_size();
        let scale = window.scale_factor();
        // Вертикальный кадр посередине, как на телефоне.
        let height = (view.height / px(1.) - 100.).max(240.);
        // Уже 300 не становимся: в низком окне поле ответа и реакции не помещались.
        let width = (height * 9. / 16.).max(300.).min(view.width / px(1.) - 160.).max(200.);
        // Под шапкой и ответом кадр ниже колонки: картинку вписываем в то, что остаётся.
        let tall = (height - 100.).max(160.);

        let path = self.stories.files.get(&at).cloned();
        let failed = self.stories.failed.get(&at).cloned();
        let mut media: Option<AnyElement> = None;
        if let Some(path) = path.filter(|p| p.extension().is_none_or(|e| e != "mp4")) {
            // Картинка разбирается в фоне; пока её нет, отсчёт не идёт.
            let key = photo::Key::full(path);
            let full = photo::load_fitted(&key, window, cx);
            if let Some(full) = full {
                let v = self.stories.viewer.as_mut()?;
                v.loaded = Some(key);
                let size = full.size(0);
                let (w, h) = (i32::from(size.width) as f32 / scale, i32::from(size.height) as f32 / scale);
                let k = (width / w).min(tall / h);
                media = Some(img(ImageSource::from(full)).w(px(w * k)).h(px(h * k)).into_any_element());
            }
        }
        let v = self.stories.viewer.as_ref()?;
        if let Some(frame) = v.video.as_ref().and_then(|v| v.frame()) {
            media = Some(img(ImageSource::from(frame)).size_full().object_fit(ObjectFit::Contain).into_any_element());
        }
        let part = match &v.video {
            Some(video) if !video.total.is_zero() => video.position().as_secs_f32() / video.total.as_secs_f32(),
            Some(_) => 0.,
            None => v.shown.as_secs_f32() / PHOTO_SECONDS,
        }
        .clamp(0., 1.);
        let note = v.note.clone();
        let deleting = v.deleting;
        let fade = ("story-media", ((at.0 as u64) << 32 | at.1 as u32 as u64) as usize);

        let white = |a: f32| hsla(0., 0., 1., a);
        let bars = div().flex().gap(px(3.)).children((0..person.stories.len()).map(|i| {
            let done = match i.cmp(&index) {
                std::cmp::Ordering::Less => 1.,
                std::cmp::Ordering::Equal => part,
                std::cmp::Ordering::Greater => 0.,
            };
            div().flex_1().h(px(3.)).rounded_full().overflow_hidden().bg(white(0.3)).child(div().h_full().w(relative(done)).bg(white(0.95)))
        }));
        let picture = person.avatar.clone().or_else(|| self.avatars.get(&at.0).cloned());
        let button = |id: &'static str| {
            div().id(id).px_3().py_1().rounded(px(10.)).bg(white(0.12)).hover(|s| s.bg(white(0.24))).cursor_pointer().text_sm()
        };
        let (peer, me, hidden) = (person.id, person.me, person.hidden);
        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .child(mac::avatar(peer, &person.name, picture, 34.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(person.name.clone()))
                    .child(div().text_xs().text_color(white(0.6)).child(ago(story.date))),
            )
            .children((!me && !posted).then(|| {
                button("story-hide-open")
                    .on_click(cx.listener(move |this, _, window, cx| this.hide_stories(peer, !hidden, window, cx)))
                    .child(if hidden { tr("Вернуть", "Unhide") } else { tr("Скрыть", "Hide") })
            }))
            .children(me.then(|| {
                button("story-delete")
                    .when(deleting, |d| d.bg(c(0xc0392b)))
                    .on_click(cx.listener(|this, click, _, cx| {
                        // Двойной щелчок не должен и спросить, и удалить.
                        if !super::motion::repeated(click) {
                            this.delete_story(cx);
                        }
                    }))
                    .child(if deleting { tr("Точно удалить?", "Delete for good?") } else { tr("Удалить", "Delete") })
            }))
            .child(button("story-close").on_click(cx.listener(|this, _, window, cx| this.close_story(window, cx))).child("✕"));

        let frame = div()
            .id("story-frame")
            .relative()
            .w(px(width))
            .flex_1()
            .min_h_0()
            .rounded(px(14.))
            .overflow_hidden()
            .bg(hsla(0., 0., 0.08, 1.))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                window.prevent_default();
                window.focus(&this.stories.focus, cx);
                if let Some(v) = &mut this.stories.viewer {
                    v.held = Some(Instant::now());
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(move |this, ev: &MouseUpEvent, window, cx| {
                let Some(since) = this.stories.viewer.as_mut().and_then(|v| v.held.take()) else { return };
                if since.elapsed() < TAP {
                    // Левая треть листает назад.
                    let left = (window.viewport_size().width - px(width)) / 2.;
                    let by = if ev.position.x < left + px(width / 3.) { -1 } else { 1 };
                    this.story_step(by, false, window, cx);
                }
            }))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, _| {
                if let Some(v) = &mut this.stories.viewer {
                    v.held = None;
                }
            }))
            .map(|d| match (media, failed) {
                (Some(media), _) => d.child(motion::enter(div().size_full().flex().items_center().justify_center().child(media), fade, theme::FADE, |el, t| el.opacity(t))),
                (None, Some(error)) => d.child(div().px_4().text_center().text_sm().text_color(white(0.7)).child(error)),
                (None, None) => d.child(div().text_color(white(0.7)).child(tr("загрузка…", "loading…"))),
            })
            .children((!story.caption.is_empty()).then(|| {
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .w_full()
                    .max_h(relative(0.4))
                    .overflow_hidden()
                    .px_4()
                    .py_3()
                    .bg(hsla(0., 0., 0., 0.6))
                    .text_sm()
                    .text_center()
                    .child(story.caption.clone())
            }));

        let reactions = div().flex().justify_center().gap_1().children(REACTIONS.iter().enumerate().map(|(i, &emoji)| {
            let on = story.reaction.as_deref() == Some(emoji);
            div()
                .id(("story-react", i))
                .px_2()
                .py_1()
                .rounded_full()
                .cursor_pointer()
                .when(on, |d| d.bg(white(0.25)))
                .hover(|s| s.bg(white(0.15)))
                .on_click(cx.listener(move |this, _, _, cx| this.story_react(emoji, cx)))
                .child(emoji)
        }));
        let answer = div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().min_w_0().rounded_full().px_3().py_1().bg(white(0.1)).child(Input::new(&self.stories.reply).appearance(false).bordered(false)))
            .child(button("story-send").on_click(cx.listener(|this, _, window, cx| this.story_reply(window, cx))).child(tr("Отправить", "Send")));
        let hint = note.or_else(|| {
            (settings::ghost() && !me).then(|| tr("Просмотр не отмечается. Ответ и реакция выдадут вас.", "The view is not reported. A reply or reaction gives you away.").to_string())
        });

        let column = div()
            .w(px(width))
            .h_full()
            .py_3()
            .flex()
            .flex_col()
            .gap_2()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(bars)
            .child(header)
            .child(frame)
            .children((!me).then_some(reactions))
            .children((!me).then_some(answer))
            .children(hint.map(|h| div().text_xs().text_center().text_color(white(0.55)).child(h)));

        let arrow = |id: &'static str, glyph: &'static str, by: isize, whole: bool, cx: &mut Context<Self>| {
            div()
                .id(id)
                .size(px(40.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(white(0.12))
                .hover(|s| s.bg(white(0.24)))
                .cursor_pointer()
                .text_xl()
                .child(glyph)
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.story_step(by, whole, window, cx);
                }))
        };
        let side = |by: isize, cx: &mut Context<Self>| {
            let person = stories::step_person(self.stories.list(), at.0, by).is_some();
            let (one, many) = if by < 0 { ("story-prev", "story-prev-person") } else { ("story-next", "story-next-person") };
            div()
                .w(px(56.))
                .flex()
                .flex_col()
                .items_center()
                .gap_3()
                .child(arrow(one, if by < 0 { "‹" } else { "›" }, by, false, cx))
                .children(person.then(|| arrow(many, if by < 0 { "«" } else { "»" }, by, true, cx)))
        };
        let (left, right) = (side(-1, cx), side(1, cx));

        Some(
            div()
                .id("story-viewer")
                .track_focus(&self.stories.focus)
                .absolute()
                .inset_0()
                .occlude()
                .bg(hsla(0., 0., 0., 0.94))
                .text_color(white(0.95))
                .flex()
                .items_center()
                .justify_center()
                .gap_3()
                // Щелчок мимо кадра закрывает.
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close_story(window, cx)))
                .child(left)
                .child(column)
                .child(right)
                .into_any_element(),
        )
    }
}
