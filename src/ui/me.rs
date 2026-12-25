//! «Мой профиль» в настройках: фото, имя, «о себе» и @username.

use gpui_kit::{
    assets::IconName,
    component::input::InputState,
    prelude::FluentBuilder as _,
    *,
};

use super::{Cielgram, mac, motion};
use crate::{
    lang::tr,
    me::{self, Profile, Reply, Request},
    model::Cmd,
    privacy,
    theme::{self, c},
};

#[derive(Clone)]
struct Confirm {
    text: String,
    button: &'static str,
    request: Request,
}

pub(super) struct Me {
    /// Открыта страница «Мой профиль».
    pub open: bool,
    /// Как на сервере.
    pub(super) profile: Option<Profile>,
    /// Значения уже спрошены, пока настройки открыты.
    asked: bool,
    /// Идёт изменение: кнопки ждут.
    busy: bool,
    /// Поля надо заполнить тем, что придёт.
    refill: bool,
    error: Option<String>,
    confirm: Option<Confirm>,
    leaving: motion::Leaving<Confirm>,
    first: Entity<InputState>,
    last: Entity<InputState>,
    about: Entity<InputState>,
    username: Entity<InputState>,
}

impl Me {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Cielgram>) -> Self {
        let mut input = |ru, en| {
            let state = cx.new(|cx| InputState::new(window, cx).placeholder(tr(ru, en)));
            cx.observe(&state, |_, _, cx| cx.notify()).detach();
            state
        };
        Self {
            open: false,
            profile: None,
            asked: false,
            busy: false,
            refill: true,
            error: None,
            confirm: None,
            leaving: Default::default(),
            first: input("Имя", "First name"),
            last: input("Фамилия", "Last name"),
            about: input("О себе", "Bio"),
            username: input("username", "username"),
        }
    }

    pub(super) fn settings_closed(&mut self) {
        (self.open, self.asked, self.refill, self.error) = (false, false, true, None);
    }

    /// Свой номер, когда профиль уже получен: по нему узнаётся «Избранное».
    pub(super) fn own_id(&self) -> Option<i64> {
        self.profile.as_ref().map(|p| p.id)
    }

    pub(super) fn covering(&self) -> bool {
        self.confirm.is_some()
    }

    pub(super) fn dismiss(&mut self) -> bool {
        self.confirm.take().is_some()
    }
}

fn field(input: &Entity<InputState>) -> AnyElement {
    mac::row_input(input).into_any_element()
}

fn button(id: &'static str, text: &str, color: u32) -> AnyElement {
    mac::row().id(id).cursor_pointer().text_color(c(color)).child(mac::label(text, "")).into_any_element()
}

impl Cielgram {
    fn me_request(&mut self, request: Request) {
        if !matches!(request, Request::Load) {
            self.me.busy = true;
            self.me.error = None;
        }
        let _ = self.tg.cmds.send(Cmd::Me(request));
    }

    pub(super) fn me_event(&mut self, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        match reply {
            // Отказ: поля возвращаются к тому, что стоит на самом деле.
            Reply::Failed(error) => (self.me.error, self.me.refill, self.me.busy) = (Some(error), true, false),
            Reply::Profile(profile) => {
                let old = self.me.profile.replace(profile.clone());
                // Набранное не затираем, пока сервер не поменял само значение.
                let changed = |pick: fn(&Profile) -> &str| self.me.refill || old.as_ref().is_none_or(|o| pick(o) != pick(&profile));
                let fields = [
                    (changed(|p| &p.first), self.me.first.clone(), profile.first.clone()),
                    (changed(|p| &p.last), self.me.last.clone(), profile.last.clone()),
                    (changed(|p| &p.about), self.me.about.clone(), profile.about.clone()),
                    (changed(|p| &p.username), self.me.username.clone(), profile.username.clone()),
                ];
                for (set, input, value) in fields {
                    if set {
                        input.update(cx, |s, cx| s.set_value(value, window, cx));
                    }
                }
                (self.me.refill, self.me.busy) = (false, false);
            }
        }
        cx.notify();
    }

    /// Строка над разделами настроек: кто вошёл, ведёт на «Мой профиль».
    pub(super) fn me_row(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !matches!(self.phase, crate::model::Phase::Ready { .. }) {
            return None;
        }
        if !self.me.asked {
            self.me.asked = true;
            self.me_request(Request::Load);
        }
        let on = self.me.open;
        let hide = privacy::on();
        let profile = self.me.profile.as_ref();
        let id = profile.map_or(0, |p| p.id);
        let name = profile.map_or_else(|| tr("Мой профиль", "My profile").to_string(), |p| privacy::person(hide, id, &p.name()));
        let handle = profile.filter(|p| !hide && !p.username.is_empty()).map_or_else(|| tr("Изменить профиль", "Edit profile").to_string(), |p| format!("@{}", p.username));
        let picture = profile.and_then(|p| p.photo.clone()).filter(|_| !hide);
        Some(
            div()
                .id("my-profile")
                .mx(px(12.))
                .px(px(12.))
                .h(px(90.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(12.))
                .rounded(px(18.))
                .cursor_pointer()
                .text_color(c(if on { theme::OUT_FG } else { theme::FG }))
                .when(on, |d| d.bg(c(theme::ACCENT_CELL)))
                .when(!on, |d| d.hover(|s| s.bg(c(theme::DIALOG_OVER))))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.me.open = true;
                    // Открыли заново: в полях то, что на сервере.
                    this.me.refill = true;
                    this.me.error = None;
                    this.account.page = None;
                    this.me_request(Request::Load);
                    cx.notify();
                }))
                .child(mac::avatar(id, &name, picture, 60.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().text_size(theme::text(theme::T_SETTING)).font_weight(FontWeight::SEMIBOLD).child(name))
                        .child(div().truncate().text_size(theme::text(12.)).opacity(0.6).child(handle)),
                )
                .child(mac::icon(IconName::ChevronRight, 15., if on { theme::OUT_FG } else { theme::SUB }))
                .into_any_element(),
        )
    }

    pub(super) fn me_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let mut content = self.me_page(cx);
        // Выход и ещё один аккаунт видны и в режиме стримера, и пока профиль грузится.
        content.push(self.account_leave(cx).into_any_element());
        let done = self.me_done(cx);
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(
                mac::page_header(
                    tr("Мой профиль", "My profile"),
                    mac::back_button("me-back").on_click(cx.listener(|this, _, _, cx| {
                        this.me.open = false;
                        cx.notify();
                    })),
                )
                .child(div().flex_1())
                .children(done),
            )
            .child(mac::page("me-page", content))
    }

    /// Имя, фамилия и «о себе» из полей ввода.
    fn me_typed(&self, cx: &App) -> (String, String, String) {
        let value = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        (value(&self.me.first), value(&self.me.last), value(&self.me.about))
    }

    /// «Готово» справа в шапке: есть что сохранить, и ввод годится.
    fn me_done(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let p = self.me.profile.as_ref()?;
        let (first, last, about) = self.me_typed(cx);
        let changed = first != p.first.trim() || last != p.last.trim() || about != p.about.trim();
        if privacy::on() || self.me.busy || !changed || me::check_details(&first, &about, p.about_limit()).is_some() {
            return None;
        }
        Some(mac::primary("me-save", tr("Готово", "Done")).h(px(30.)).px_3().occlude().on_click(cx.listener(move |this, _, _, cx| {
            this.me_request(Request::Save { first: first.clone(), last: last.clone(), about: about.clone() });
            cx.notify();
        })))
    }

    fn me_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out: Vec<AnyElement> = Vec::new();
        if let Some(error) = &self.me.error {
            out.push(mac::note(&tf!("Не получилось: {error}", "Failed: {error}")).text_color(c(theme::RED)).into_any_element());
        }
        if privacy::on() {
            out.push(mac::note(tr("Режим стримера включён: свой профиль скрыт.", "Streamer mode is on: your profile is hidden.")).into_any_element());
            return out;
        }
        let Some(p) = self.me.profile.clone() else {
            if out.is_empty() {
                out.push(mac::note(tr("Загрузка…", "Loading…")).into_any_element());
            }
            return out;
        };
        let busy = self.me.busy;
        let (first, _, about) = self.me_typed(cx);
        // Фото слева, имя и фамилия справа, как при редактировании профиля в macOS.
        let photo = div()
            .id("me-photo")
            .flex_none()
            .pl(px(theme::ROW_INSET))
            .py_2()
            .child(mac::avatar(p.id, &p.name(), p.photo.clone(), 60.))
            .when(!busy, |d| d.cursor_pointer().hover(|s| s.opacity(0.8)).on_click(cx.listener(|this, _, _, cx| this.pick_my_photo(cx))));
        let names = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(field(&self.me.first))
            .child(mac::separator())
            .child(field(&self.me.last));
        out.push(mac::card(vec![div().flex().items_center().gap_1().child(photo).child(names).into_any_element()]).into_any_element());
        out.push(mac::note(if busy {
            tr("Сохраняется…", "Saving…")
        } else {
            tr("Введите имя. Нажмите на фото, чтобы выбрать новое.", "Enter your name. Click the photo to set a new one.")
        })
        .into_any_element());

        out.push(mac::section_title(tr("О себе", "Bio")).into_any_element());
        out.push(mac::card(vec![field(&self.me.about)]).into_any_element());
        out.push(mac::note(&tf!("«О себе»: {} из {}", "Bio: {} of {}", about.chars().count(), p.about_limit())).into_any_element());
        if let Some(problem) = me::check_details(&first, &about, p.about_limit()) {
            out.push(mac::note(&problem).text_color(c(theme::RED)).into_any_element());
        }

        let name = self.me.username.read(cx).value().trim().trim_start_matches('@').to_string();
        out.push(mac::section_title(tr("Имя пользователя", "Username")).into_any_element());
        out.push(mac::card(vec![field(&self.me.username)]).into_any_element());
        if !busy && name != p.username {
            match me::check_username(&name) {
                Some(problem) => out.push(mac::note(problem).into_any_element()),
                None => {
                    let old = p.username.clone();
                    let text = if name.is_empty() { tr("Убрать имя пользователя", "Remove username") } else { tr("Сохранить имя пользователя", "Save username") };
                    out.push(
                        mac::card(vec![button("me-username", text, theme::FG)])
                            .id("me-username-card")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let request = Request::Username(name.clone());
                                if old.is_empty() {
                                    this.me_request(request);
                                } else {
                                    // Прежнее имя освобождается: сначала спросить.
                                    let button = if name.is_empty() { tr("Убрать", "Remove") } else { tr("Сменить", "Change") };
                                    this.me.confirm = Some(Confirm { text: me::confirm_username(&old, &name), button, request });
                                }
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }
            }
        }
        out.push(mac::note(tr("По имени пользователя вас находят и открывают t.me/имя.", "People find you by username and open t.me/username.")).into_any_element());
        if p.has_photo && !busy {
            out.push(
                div()
                    .pt_4()
                    .child(mac::card(vec![button("me-photo-remove", tr("Удалить фото", "Delete photo"), theme::RED)]))
                    .id("me-photo-remove-card")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let text = tr(
                            "Удалить нынешнее фото профиля? Если есть прежнее, оно снова станет главным.",
                            "Delete the current profile photo? The previous one, if any, becomes current again.",
                        );
                        this.me.confirm = Some(Confirm { text: text.into(), button: tr("Удалить фото", "Delete photo"), request: Request::RemovePhoto });
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        out
    }

    fn pick_my_photo(&mut self, cx: &mut Context<Self>) {
        let paths = crate::desktop::pick(cx, PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(tr("Выбрать фото", "Choose a photo").into()) });
        cx.spawn(async move |this, cx| {
            let Some(mut paths) = paths.await else { return };
            let Some(path) = paths.pop() else { return };
            this.update(cx, |this, cx| {
                this.me_request(Request::SetPhoto(path));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn me_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = self.me.confirm.clone();
        let (confirm, shown, open) = self.me.leaving.sample("me-confirm", now, theme::CONFIRM_IN, window, cx)?;
        let (text, button) = (confirm.text, confirm.button);
        // Смена имени — обычное действие, удаление фото и имени — нет.
        let destructive = matches!(&confirm.request, Request::RemovePhoto) || matches!(&confirm.request, Request::Username(name) if name.is_empty());
        let card = mac::confirm(
            &text,
            mac::answer("me-confirm-yes", button, destructive).on_click(cx.listener(|this, _, _, cx| {
                if let Some(confirm) = this.me.confirm.take() {
                    this.me_request(confirm.request);
                }
                cx.notify();
            })),
            mac::cancel("me-confirm-no", tr("Отмена", "Cancel")).on_click(cx.listener(|this, _, _, cx| {
                this.me.dismiss();
                cx.notify();
            })),
            shown,
        );
        let dialog = deferred(mac::overlay_at(card, shown)).with_priority(8).into_any_element();
        Some(motion::layer(dialog, open))
    }
}
