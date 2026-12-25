//! Окно «Новая история»: файл, подпись, кто увидит и сколько она будет видна.

use std::path::PathBuf;

use gpui_kit::{
    assets::IconName,
    component::input::{InputEvent, InputState},
    prelude::FluentBuilder as _,
    *,
};

use super::{Cielgram, mac};
use crate::{
    groups,
    lang::tr,
    model::Cmd,
    photo, privacy,
    stories::{Audience, Draft, HOURS, Request},
    theme::{self, c},
};

/// Сколько контактов показывать разом.
const ROWS: usize = 50;

pub(super) struct Post {
    caption: Entity<InputState>,
    find: Entity<InputState>,
    form: Option<Form>,
    /// Что демо подставит следующим: фото или видео.
    sample_video: bool,
}

#[derive(Clone)]
pub(super) struct Form {
    draft: Draft,
    busy: bool,
    error: Option<String>,
    /// Разобранная картинка предпросмотра: её надо отпустить.
    loaded: Option<photo::Key>,
}

impl Post {
    pub fn new(window: &mut Window, cx: &mut Context<Cielgram>) -> Self {
        let caption = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Подпись…", "Caption…")));
        let find = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Поиск по контактам", "Search contacts")));
        for input in [&caption, &find] {
            cx.subscribe_in(input, window, |_, _, _: &InputEvent, _, cx| cx.notify()).detach();
        }
        Self { caption, find, form: None, sample_video: false }
    }

    pub fn covering(&self) -> bool {
        self.form.is_some()
    }
}

/// Подпись на главной кнопке: по ней видно, кому уйдёт история.
fn publish_label(audience: Audience, picked: usize) -> String {
    match audience {
        Audience::Everyone => tr("Опубликовать для всех", "Post for everyone").into(),
        Audience::Contacts => tr("Опубликовать для контактов", "Post for contacts").into(),
        Audience::CloseFriends => tr("Опубликовать для близких друзей", "Post for close friends").into(),
        Audience::Selected => tf!("Опубликовать для выбранных: {picked}", "Post for selected: {picked}"),
    }
}

impl Cielgram {
    pub(super) fn open_story_post(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let post = &self.stories.post;
        for input in [&post.caption, &post.find] {
            input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.stories.post.form = Some(Form { draft: Draft::new(PathBuf::new()), busy: false, error: None, loaded: None });
        let _ = self.tg.cmds.send(Cmd::Group(groups::Request::Contacts));
        cx.notify();
    }

    /// Закрывает окно. `false`: оно и не было открыто.
    pub(super) fn close_story_post(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(form) = self.stories.post.form.take() else { return false };
        if let Some(key) = form.loaded {
            photo::release(&key, window, cx);
        }
        cx.notify();
        true
    }

    /// Выбранный файл.
    pub(super) fn story_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &mut self.stories.post.form else { return };
        if Draft::video(&path).is_none() {
            form.error = Some(tr("Нужно фото (JPG, PNG, WebP) или видео (MP4, MOV)", "A photo (JPG, PNG, WebP) or a video (MP4, MOV) is needed").into());
        } else {
            form.error = None;
            form.draft.path = path;
            if let Some(key) = form.loaded.take() {
                photo::release(&key, window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn story_published(&mut self, result: Result<(), String>, window: &mut Window, cx: &mut Context<Self>) {
        match result {
            Ok(()) => {
                self.close_story_post(window, cx);
            }
            Err(error) => {
                let text = tf!("История не опубликована: {error}", "The story was not posted: {error}");
                match &mut self.stories.post.form {
                    Some(form) => (form.busy, form.error) = (false, Some(text)),
                    None => self.error = Some(text),
                }
            }
        }
    }

    fn pick_story_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // В демо системное окно не открывается: подставляем пример.
        if crate::desktop::demo() {
            let video = self.stories.post.sample_video;
            self.stories.post.sample_video = !video;
            let _ = self.tg.cmds.send(Cmd::Stories(Request::Sample { video }));
            return;
        }
        let paths = crate::desktop::pick(cx, PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("Выбрать фото или видео", "Choose a photo or a video").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = paths.await.and_then(|mut p| p.pop()) else { return };
            this.update_in(cx, |this, window, cx| this.story_file(path, window, cx)).ok();
        })
        .detach();
    }

    fn publish_story(&mut self, cx: &mut Context<Self>) {
        let caption = self.stories.post.caption.read(cx).value().trim().to_string();
        let Some(form) = &mut self.stories.post.form else { return };
        if form.busy || form.draft.path.as_os_str().is_empty() {
            return;
        }
        if form.draft.audience == Audience::Selected && form.draft.users.is_empty() {
            form.error = Some(tr("Отметьте, кому показать", "Pick who can see it").into());
        } else {
            (form.busy, form.error) = (true, None);
            let draft = Draft { caption, ..form.draft.clone() };
            let _ = self.tg.cmds.send(Cmd::Stories(Request::Post(draft)));
        }
        cx.notify();
    }

    fn set_draft(&mut self, change: impl FnOnce(&mut Draft), cx: &mut Context<Self>) {
        if let Some(form) = self.stories.post.form.as_mut().filter(|f| !f.busy) {
            change(&mut form.draft);
            form.error = None;
            cx.notify();
        }
    }

    pub(super) fn story_post_form(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Режим стримера включили, пока окно открыто: контакты и файл не показываем.
        if privacy::on() {
            return None;
        }
        let now = self.stories.post.form.clone();
        let (form, shown, open) = self.motion.story_post.sample("story-post", now, theme::BOX, window, cx)?;
        let draft = form.draft.clone();
        let (busy, error) = (form.busy, form.error.clone());

        let mut picture: Option<AnyElement> = None;
        if Draft::video(&draft.path) == Some(false) {
            let key = photo::Key::full(draft.path.clone());
            if let Some(full) = photo::load_fitted(&key, window, cx) {
                if let Some(form) = &mut self.stories.post.form {
                    form.loaded = Some(key);
                }
                picture = Some(img(ImageSource::from(full)).w_full().h(px(180.)).object_fit(ObjectFit::Contain).into_any_element());
            }
        }
        let name = draft.path.file_name().map(|n| n.to_string_lossy().chars().take(34).collect::<String>());
        let pick_text = match &name {
            Some(name) if Draft::video(&draft.path) == Some(true) => name.clone(),
            Some(_) => tr("Выбрать другой файл", "Choose another file").into(),
            None => tr("Выбрать фото или видео", "Choose a photo or a video").into(),
        };

        let mut card = mac::sheet(400.)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(mac::sheet_header(
                tr("Новая история", "New story"),
                mac::icon_button("story-post-close", IconName::Close).on_click(cx.listener(|this, _, window, cx| {
                    this.close_story_post(window, cx);
                })),
            ))
            .children(picture)
            .child(mac::link("story-post-pick", &pick_text).on_click(cx.listener(|this, _, window, cx| {
                if this.stories.post.form.as_ref().is_some_and(|f| !f.busy) {
                    this.pick_story_file(window, cx);
                }
            })))
            .child(mac::field(&self.stories.post.caption));

        let audience = |id: &'static str, text: &str, value: Audience, cx: &mut Context<Self>| {
            mac::segment(id, text, value == draft.audience).on_click(cx.listener(move |this, _, _, cx| this.set_draft(|d| d.audience = value, cx)))
        };
        card = card.child(mac::section_title(tr("Кто увидит", "Who can see it"))).child(
            mac::segments()
                .child(audience("story-all", tr("Все", "Everyone"), Audience::Everyone, cx))
                .child(audience("story-contacts", tr("Контакты", "Contacts"), Audience::Contacts, cx))
                .child(audience("story-close-friends", tr("Близкие", "Close friends"), Audience::CloseFriends, cx))
                .child(audience("story-selected", tr("Выбранные", "Selected"), Audience::Selected, cx)),
        );
        if draft.audience == Audience::Selected {
            let find = self.stories.post.find.read(cx).value().to_lowercase();
            let contacts = self.groups.contacts();
            let empty = match contacts {
                None => Some(tr("Загрузка контактов…", "Loading contacts…")),
                Some(list) if !list.iter().any(|p| p.name.to_lowercase().contains(&find)) => Some(tr("Никого не нашлось", "Nobody found")),
                _ => None,
            };
            let rows: Vec<AnyElement> = contacts
                .into_iter()
                .flatten()
                .filter(|p| p.name.to_lowercase().contains(&find))
                // Строки строятся все сразу, поэтому их немного: остальных находят поиском.
                .take(ROWS)
                .map(|p| {
                    let (id, on) = (p.id, draft.users.contains(&p.id));
                    mac::row()
                        .id(("story-pick", id as usize))
                        .justify_start()
                        .gap_3()
                        .cursor_pointer()
                        .child(mac::avatar(id, &p.name, None, 28.))
                        .child(div().flex_1().min_w_0().truncate().child(p.name.clone()))
                        .child(
                            div()
                                .size(px(20.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .border_1()
                                .border_color(c(theme::DIALOG_ACTIVE))
                                .when(on, |d| d.bg(c(theme::on_colors().0)).child(mac::icon(IconName::Check, 13., theme::on_colors().1))),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_draft(
                                |d| {
                                    if on {
                                        d.users.retain(|&u| u != id);
                                    } else {
                                        d.users.push(id);
                                    }
                                },
                                cx,
                            )
                        }))
                        .into_any_element()
                })
                .collect();
            card = card
                .child(mac::field(&self.stories.post.find))
                .children(empty.map(mac::note))
                .child(div().id("story-people").max_h(px(150.)).overflow_y_scroll().children(rows));
        }

        let hours = |i: usize, value: u32, cx: &mut Context<Self>| {
            const IDS: [&str; 4] = ["story-6h", "story-12h", "story-24h", "story-48h"];
            mac::segment(IDS[i], &tf!("{value} ч", "{value} h"), value == draft.hours)
                .on_click(cx.listener(move |this, _, _, cx| this.set_draft(|d| d.hours = value, cx)))
        };
        let durations: Vec<_> = HOURS.iter().enumerate().map(|(i, &h)| hours(i, h, cx)).collect();
        let toggle = |id: &'static str, text: &str, on: bool| mac::row().id(id).cursor_pointer().child(mac::label(text, "")).child(mac::switch(on));
        let ready = !draft.path.as_os_str().is_empty() && !busy;
        let button = if busy { tr("Публикуется…", "Posting…").to_string() } else { publish_label(draft.audience, draft.users.len()) };
        card = card
            .child(mac::section_title(tr("Сколько видна", "How long it stays")))
            .child(mac::segments().children(durations))
            .children((draft.hours != 24).then(|| mac::note(tr("Срок, отличный от 24 часов, доступен только с Premium.", "Anything but 24 hours needs Premium."))))
            .child(mac::card(vec![
                toggle("story-pinned", tr("Оставить в профиле", "Keep in the profile"), draft.pinned)
                    .on_click(cx.listener(|this, _, _, cx| this.set_draft(|d| d.pinned = !d.pinned, cx)))
                    .into_any_element(),
                toggle("story-protect", tr("Запретить копирование", "Forbid copying"), draft.protect)
                    .on_click(cx.listener(|this, _, _, cx| this.set_draft(|d| d.protect = !d.protect, cx)))
                    .into_any_element(),
            ]))
            .children(error.map(|e| div().text_sm().text_color(c(0xff6b6b)).child(e)))
            .child(
                mac::primary("story-publish", &button)
                    .when(!ready, |d| d.opacity(0.4))
                    .on_click(cx.listener(|this, _, _, cx| this.publish_story(cx))),
            );
        Some(super::motion::layer(deferred(mac::overlay_at(card, shown)).with_priority(8).into_any_element(), open))
    }
}
