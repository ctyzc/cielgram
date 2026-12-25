//! Настройки, как в macOS: разделы в боковой панели, карточки с переключателями справа.

use gpui_kit::{assets::IconName, prelude::FluentBuilder as _, *};

use super::{Cielgram, account, mac};
use crate::{
    lang::tr,
    privacy, settings,
    theme::{self, c},
};

/// Плитки значков серые, как в macOS.
const TILE: u32 = 0x8e8e93;

/// Разделы настроек: значок, цвет плитки, названия.
const SECTIONS: [(IconName, u32, &str, &str); 8] = [
    (IconName::Settings, TILE, "Основные", "General"),
    (IconName::Bell, TILE, "Уведомления", "Notifications"),
    (IconName::Lock, TILE, "Конфиденциальность", "Privacy"),
    (IconName::Palette, TILE, "Оформление", "Appearance"),
    (IconName::HardDrive, TILE, "Данные и память", "Data and Storage"),
    (IconName::Globe, TILE, "Прокси", "Proxy"),
    (IconName::Sparkles, TILE, "cielgram", "cielgram"),
    (IconName::Brush, TILE, "Кастомизация", "Customisation"),
];

impl Cielgram {
    /// Список разделов вместо списка чатов.
    pub(super) fn settings_sidebar(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let me = self.me_row(cx);
        let rows = SECTIONS.iter().enumerate().map(|(i, (icon, tile, ru, en))| {
            let on = self.settings_section == i && !self.me.open;
            let ink = if on { theme::OUT_FG } else { theme::FG };
            // Цветной акцент красит плитку значка; на выбранной (светлой) строке — сам значок.
            let (tile_bg, tile_ink) = match (theme::tinted(), on) {
                (true, false) => (theme::out_bg(), theme::OUT_FG),
                (true, true) => (theme::OUT_FG, theme::out_bg()),
                (false, false) => (*tile, 0xffffff),
                (false, true) => (theme::OUT_FG, 0xffffff),
            };
            div()
                .id(("section", i))
                .mx(px(12.))
                .px(px(12.))
                .h(px(theme::SETTING_ROW))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(12.))
                .text_size(theme::text(theme::T_SETTING))
                .rounded_full()
                .cursor_pointer()
                .text_color(c(ink))
                .when(on, |d| d.bg(c(theme::ACCENT)).font_weight(FontWeight::MEDIUM))
                .when(!on, |d| d.hover(|s| s.bg(c(theme::DIALOG_OVER))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings_section = i;
                    this.account.page = None;
                    this.me.open = false;
                    cx.notify();
                }))
                .child(
                    div()
                        .size(px(24.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .bg(c(tile_bg))
                        .child(mac::icon(*icon, 16., tile_ink)),
                )
                .child(div().flex_1().min_w_0().truncate().child(tr(ru, en)))
                .child(mac::icon(IconName::ChevronRight, 15., if on { theme::OUT_FG } else { theme::SUB }))
        }).collect::<Vec<_>>();
        div()
            .id("settings-sections")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .pt_2()
            // Список кончается над нижней панелью: под ней строки просвечивали и читались кашей.
            .mb(px(66.))
            .children(me)
            .child(self.account_profile(cx))
            // Разделы отделены от аккаунтов промежутком, как в macOS.
            .child(div().h(px(20.)).flex_none())
            .children(rows)
    }

    /// Правая часть: кнопка назад, заголовок и карточки раздела.
    pub(super) fn settings_pane(&mut self, cx: &mut Context<Self>) -> Div {
        if self.me.open {
            return self.me_pane(cx);
        }
        let section = self.settings_section.min(SECTIONS.len() - 1);
        if section == account::SECTION {
            if let Some(page) = self.account.page {
                return self.account_pane(page, cx);
            }
        }
        let (.., ru, en) = SECTIONS[section];
        let content = self.settings_cards(section, cx);
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(mac::page_header(
                tr(ru, en),
                mac::back_button("settings-close")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings_open = false;
                        cx.notify();
                    })),
            ))
            // Как в macOS: переход внутри настроек мгновенный.
            .child(mac::page("settings-page", content))
    }

    /// До входа главного окна нет: те же карточки всех разделов в окне поверх.
    pub(super) fn settings_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut all = Vec::new();
        for (i, (.., ru, en)) in SECTIONS.iter().enumerate() {
            all.push(mac::section_title(tr(ru, en)).into_any_element());
            all.extend(self.settings_cards(i, cx));
        }
        let header = div()
            .flex()
            .justify_between()
            .items_center()
            .pb_2()
            .child(div().text_lg().child(tr("Настройки", "Settings")))
            .child(mac::close_button("settings-close").on_click(cx.listener(|this, _, _, cx| {
                this.settings_open = false;
                cx.notify();
            })));
        let panel = div()
            .w(px(480.))
            .p_4()
            .flex()
            .flex_col()
            .rounded(px(theme::R_PANEL))
            .bg(c(theme::BACKDROP))
            .border_1()
            .border_color(c(theme::BORDER))
            .min_h_0()
            .child(header)
            .child(div().id("settings-card").min_h_0().overflow_y_scroll().flex().flex_col().gap_2().children(all));
        deferred(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(0., 0., 0., 0.55))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.settings_open = false;
                    cx.notify();
                }))
                .child(div().max_h_full().min_h_0().flex().flex_col().py_2().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(panel)),
        )
        .with_priority(20)
        .into_any_element()
    }

    /// Строка с переключателем.
    fn toggle_row(&self, key: &'static str, label: &str, hint: &str, on: bool, set: fn(bool), cx: &mut Context<Self>) -> AnyElement {
        mac::row()
            .id(key)
            .cursor_pointer()
            .on_click(cx.listener(move |_, _, _, cx| {
                set(!on);
                settings::save();
                cx.notify();
            }))
            .child(mac::label(label, hint))
            .child(mac::switch(on))
            .into_any_element()
    }

    fn settings_cards(&mut self, section: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match section {
            0 => vec![
                mac::card(vec![
                    self.toggle_row("set-tray", tr("Сворачивать в трей", "Close to tray"), tr("Крестик прячет окно в трей, выйти можно из меню значка", "The close button hides the window in the tray; quit from the icon menu"), settings::close_to_tray(), settings::set_close_to_tray, cx),
                    self.toggle_row("set-stories", tr("Истории", "Stories"), tr("Ряд над списком чатов и кольца вокруг аватаров", "A row above the chat list and rings around avatars"), settings::stories(), settings::set_stories, cx),
                ])
                .into_any_element(),
                mac::section_title(tr("Язык интерфейса", "Interface language")).into_any_element(),
                self.interface_language(cx),
                mac::note(tr("Часть надписей сменится после перезапуска.", "Some labels change after a restart.")).into_any_element(),
                mac::section_title(tr("Переводить на", "Translate into")).into_any_element(),
                self.language_setting(cx),
                mac::section_title(tr("Обновления", "Updates")).into_any_element(),
                mac::card(vec![
                    self.toggle_row("set-updates", tr("Проверять обновления", "Check for updates"), tr("Раз в сутки спрашивает GitHub о новой версии, ставит только после нажатия", "Asks GitHub for a new version once a day, installs only after you click"), settings::check_updates(), settings::set_check_updates, cx),
                    mac::row()
                        .id("check-updates")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.updates.update(cx, |u, cx| u.check(true, cx));
                        }))
                        .child(mac::label(&tf!("Проверить сейчас (версия {})", "Check now (version {})", crate::update::CURRENT), ""))
                        .child(mac::icon(IconName::ChevronRight, 15., theme::SUB))
                        .into_any_element(),
                ])
                .into_any_element(),
            ],
            1 => vec![mac::card(vec![
                self.toggle_row("set-notify", tr("Уведомления", "Notifications"), tr("Всплывающее окно о новом сообщении, когда окно не в фокусе", "A popup for a new message while the window is not focused"), settings::notify(), settings::set_notify, cx),
                self.toggle_row("set-flash", tr("Мигание на панели задач", "Taskbar flashing"), tr("Кнопка окна мигает при новом сообщении", "The window button flashes on a new message"), settings::flash(), settings::set_flash, cx),
            ])
            .into_any_element()],
            2 => {
                let mut list = vec![mac::card(vec![
                    self.toggle_row("set-ghost", tr("Режим призрака", "Ghost mode"), tr("Собеседник не видит, что вы прочитали", "Others do not see that you have read their messages"), settings::ghost(), settings::set_ghost, cx),
                    self.toggle_row("set-streamer", tr("Режим стримера", "Streamer mode"), tr("Окно не видно в демонстрации экрана, записи и на снимках. На самом экране всё остаётся как есть", "The window is not visible in screen sharing, recordings and screenshots. On your screen nothing changes"), settings::streamer(), settings::set_streamer, cx),
                    mac::row()
                        .id("open-filters")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| this.open_filters(cx)))
                        .child(mac::label(tr("Фильтры сообщений", "Message filters"), ""))
                        .child(mac::icon(IconName::ChevronRight, 15., theme::SUB))
                        .into_any_element(),
                ])
                .into_any_element()];
                if !privacy::apply_capture() {
                    list.push(div().px_3().text_xs().text_color(c(theme::RED)).child(tr("Windows не дала убрать окно из захвата экрана", "Windows did not allow removing the window from screen capture")).into_any_element());
                }
                list.extend(self.account_cards(cx));
                list
            }
            3 => self.look_cards(cx),
            4 => vec![
                mac::card(vec![
                    self.toggle_row("set-keep", tr("Сохранять удалённые сообщения", "Keep deleted messages"), tr("Удалённые собеседником остаются у вас с пометкой корзины", "Messages deleted by others stay with you, marked with a bin"), settings::keep_deleted(), settings::set_keep_deleted, cx),
                    self.toggle_row("set-keep-edits", tr("Сохранять историю изменений", "Keep edit history"), tr("Прежние тексты открываются из меню изменённого сообщения", "Old texts open from the menu of an edited message"), settings::keep_edits(), settings::set_keep_edits, cx),
                    self.toggle_row("set-fade-deleted", tr("Полупрозрачные удалённые", "Translucent deleted messages"), "", settings::fade_deleted(), settings::set_fade_deleted, cx),
                ])
                .into_any_element(),
                mac::section_title(tr("Кэш переписок", "Chat cache")).into_any_element(),
                mac::card(vec![mac::row()
                    .id("cache-clear")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        crate::history_cache::clear();
                        this.synced.clear();
                        cx.notify();
                    }))
                    .child(mac::label(&tf!("Очистить ({} КБ)", "Clear ({} KB)", crate::history_cache::size().div_ceil(1024)), ""))
                    .into_any_element()])
                .into_any_element(),
                mac::note(tr(
                    "Последние сообщения открытых чатов лежат на этом компьютере зашифрованными, чтобы чат открывался сразу. Сохранённые удалённые сюда не входят.",
                    "The latest messages of opened chats are stored encrypted on this computer, so chats open at once. Kept deleted messages are not part of it.",
                ))
                .into_any_element(),
            ],
            6 => self.extras_cards(cx),
            7 => self.custom_cards(cx),
            _ => {
                let mut list = vec![
                    mac::section_title("SOCKS5 · MTProxy").into_any_element(),
                    mac::card(vec![
                        mac::row_input(&self.proxy_input).into_any_element(),
                        mac::row()
                            .id("proxy-save")
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.save_proxy(cx)))
                            .child(mac::label(tr("Сохранить", "Save"), ""))
                            .into_any_element(),
                        mac::row()
                            .id("proxy-restart")
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.may_leave(super::leave::Leave::Restart, cx);
                            }))
                            .child(mac::label(tr("Перезапустить", "Restart"), ""))
                            .into_any_element(),
                    ])
                    .into_any_element(),
                    mac::note(tr("SOCKS5: адрес:порт или имя:пароль@адрес:порт. MTProxy: вставьте ссылку tg://proxy или t.me/proxy. Пусто — без прокси. Пароль и секрет хранятся на этом компьютере без шифрования. Через MTProxy работает только Telegram: курсы валют и обновления не проверяются.", "SOCKS5: host:port or user:password@host:port. MTProxy: paste a tg://proxy or t.me/proxy link. Empty means no proxy. The password and secret are stored on this computer unencrypted. Only Telegram works through MTProxy: exchange rates and updates are not checked.")).into_any_element(),
                ];
                if let Some(note) = self.proxy_note.clone() {
                    list.push(mac::note(&note).into_any_element());
                }
                list
            }
        }
    }
}
