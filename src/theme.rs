//! Тема ciel: цвета, скругления, шрифты, размеры и длительности анимаций — в одном месте.
//! Значения сняты с Telegram для macOS. Настройки «Кастомизации» действуют поверх них.

// Часть значений ещё не занята: окна переезжают на них по очереди.
#![allow(dead_code)]

use std::time::Duration;

use gpui_kit::{Hsla, Rems, Rgba, rems, rgb};

use crate::extras::Tone;

pub fn c(hex: u32) -> Hsla {
    Hsla::from(Rgba::from(rgb(toned(hex, crate::extras::tone()))))
}

/// Нейтральные цвета палитры в выбранном оттенке; остальные цвета не меняются.
/// Цвет узнаётся по значению в графите, поэтому значения в первом столбце не повторяются.
fn toned(hex: u32, tone: Tone) -> u32 {
    // Графит, чёрный, тёмно-синий.
    const NEUTRAL: [(u32, u32, u32); 14] = [
        (BACKDROP, 0x000000, 0x0e1621),
        (PANEL, 0x0b0b0b, 0x17212b),
        (COMPOSE, 0x101010, 0x1b2734),
        (SEARCH_BG, 0x131313, 0x242f3d),
        (DIALOG_OVER, 0x181818, 0x202b36),
        (BORDER, 0x202020, 0x253242),
        (OUT_GRAPHITE, 0x222222, 0x2b5278),
        (DIALOG_ACTIVE, 0x2a2a2a, 0x2f4a66),
        (SEPARATOR, 0x1a1a1a, 0x1f2a36),
        (MENU_BG, 0x141414, 0x1e2935),
        (MENU_OVER, 0x262626, 0x2c3e52),
        (MENU_EDGE, 0x2a2a2a, 0x2d3d4f),
        (MENU_LINE, 0x282828, 0x2b3a4b),
        (SWITCH_OFF, 0x242424, 0x2a3746),
    ];
    let Some(&(_, black, navy)) = NEUTRAL.iter().find(|(graphite, ..)| *graphite == hex) else { return hex };
    match tone {
        Tone::Graphite => hex,
        Tone::Black => black,
        Tone::Navy => navy,
    }
}

// Палитра Telegram для macOS, снятая с экрана: нейтральный графит, белый акцент.
pub const BACKDROP: u32 = 0x111111; // фон чата и правой панели
pub const PANEL: u32 = 0x191919; // боковая колонка и карточки настроек
pub const COMPOSE: u32 = 0x181818; // плавающие капсулы шапки, поле ввода, круглые кнопки
pub const BORDER: u32 = 0x262626; // кромка капсул и панелей
pub const SEPARATOR: u32 = 0x212121; // черта между строками
pub const SEARCH_BG: u32 = 0x1a1a1a;
pub const FG: u32 = 0xe4e4e4;
pub const SUB: u32 = 0xadadad;
pub const DIALOG_OVER: u32 = 0x222222; // наведение на строку
pub const DIALOG_ACTIVE: u32 = 0x393939; // выбранный чат и выбранный вариант
pub const DIALOG_TEXT: u32 = 0xadadad;
pub const IN_BG: u32 = 0x222222; // входящий пузырь
/// Свой пузырь на графитовом акценте и цитата внутри него.
pub const OUT_GRAPHITE: u32 = 0x3e3e3e;
pub const OUT_QUOTE: u32 = 0x4f4f4f;
/// Светлый акцент: значок непрочитанного, выбранный раздел настроек, главная кнопка.
/// Текст на нём — `OUT_FG`.
pub const ACCENT: u32 = 0xe3e3e3;
/// Выбранная ячейка своего профиля в настройках.
pub const ACCENT_CELL: u32 = 0xcacaca;
pub const SHORTCUT: u32 = 0x878787; // сочетания клавиш в меню
pub const CALL_GREEN: u32 = 0x388740; // стрелка звонка
pub const SWITCH_ON: u32 = 0x7e7e7e;
pub const SWITCH_OFF: u32 = 0x303030;
pub const SWITCH_KNOB: u32 = 0xffffff;
pub const MENU_BG: u32 = 0x252525;
pub const MENU_OVER: u32 = 0x353535;
/// Цвета своих сообщений и включённых кнопок: фон, мелкий текст на нём, основной текст.
/// Первый — графит, как в macOS; остальные светлые, с тёмным текстом.
pub const ACCENTS: [(u32, u32, u32); 7] = [
    (OUT_GRAPHITE, SUB, FG), // графит
    (0xcfe3ff, 0x54657d, OUT_FG), // голубой
    (0xd3f2d0, 0x56704f, OUT_FG), // зелёный
    (0xe6dcff, 0x665c80, OUT_FG), // сиреневый
    (0xffe4c7, 0x7d654a, OUT_FG), // персиковый
    (0xffdbe8, 0x80596a, OUT_FG), // розовый
    (0xf5f6f9, 0x6e6f72, OUT_FG), // белый
];

fn accent() -> (u32, u32, u32) {
    ACCENTS.get(usize::from(crate::settings::accent())).copied().unwrap_or(ACCENTS[0])
}
pub fn out_bg() -> u32 {
    accent().0
}
pub fn out_date() -> u32 {
    accent().1
}
pub fn out_fg() -> u32 {
    accent().2
}
/// Тёмный ли пузырь своих сообщений: от этого зависит оттенок ссылок.
pub fn out_dark() -> bool {
    out_fg() != OUT_FG
}
/// Фон и текст включённой кнопки: на графитовом акценте она должна отличаться от выключенной.
pub fn on_colors() -> (u32, u32) {
    if out_dark() { (ACCENT, OUT_FG) } else { (out_bg(), out_fg()) }
}
/// Галочки прочитанного: голубые и на тёмном, и на светлом пузыре.
pub fn read_tick() -> u32 {
    if out_dark() { 0x5eb5f7 } else { 0x1b86e0 }
}
/// Цветной ли акцент: графит по умолчанию значки настроек не красит.
pub fn tinted() -> bool {
    !out_dark()
}
/// Цвет упоминаний, хэштегов и карточек ссылок.
pub fn link(outgoing: bool) -> u32 {
    if outgoing && !out_dark() { 0x1d5fbf } else { 0x7ab3ff }
}
/// Тёмный текст на светлом: значки непрочитанного и светлые акценты.
pub const OUT_FG: u32 = 0x0d0e11;
pub const IN_DATE: u32 = 0x858585;
pub const BADGE_MUTED: u32 = 0x505050;
pub const RED: u32 = 0xe56362; // опасное действие

// Скругления, в логических пикселях. Кнопки, поля ввода и нижняя панель — полная «таблетка».
pub const R_WINDOW: f32 = 22.0;
pub const R_PANEL: f32 = 20.0; // боковая колонка и окна поверх
pub const R_CARD: f32 = 20.0; // карточка настроек
pub const R_BUBBLE: f32 = 16.0;
pub const R_BOX: f32 = 16.0; // прочие блоки, у которых своего значения нет
pub const R_MENU: f32 = 13.0;
pub const R_SELECTED: f32 = 13.0; // выбранный чат
// Меню: то, чего нет в общих значениях выше.
pub const MENU_EDGE: u32 = 0x3c3c3c; // кромка панели
pub const MENU_LINE: u32 = 0x383838; // разделитель
pub const MENU_TEXT: u32 = 0xe4e4e4;
pub const MENU_HINT: u32 = 0x878787; // сочетания клавиш и стрелка подменю
pub const R_MENU_ROW: f32 = 7.0;
pub const MENU_ROW: f32 = 28.0; // шаг строк
pub const R_BUTTON: f32 = 17.0;
pub const R_ROW: f32 = 8.0; // подсветка короткой строки и маленькой кнопки
pub const R_MARK: f32 = 5.0; // квадратик галочки
pub const R_TILE: f32 = 7.0; // плитка значка в настройках

// Ширина окон поверх программы: вопрос, окно с формой или списком, широкий список.
pub const DIALOG_SMALL: f32 = 281.0; // подтверждение
pub const DIALOG: f32 = 400.0;
pub const DIALOG_WIDE: f32 = 440.0;
pub const DIALOG_FORWARD: f32 = 361.0;
pub const R_DIALOG: f32 = 26.0; // подтверждение
pub const R_FORWARD: f32 = 22.0;
pub const PROFILE_COLUMN: f32 = 673.0; // профиль шире настроек
pub const DIALOG_BG: u32 = 0x222222;
pub const DIALOG_CANCEL: u32 = 0x343438;
pub const DIALOG_NEUTRAL: u32 = 0x55555a; // действие без потерь
pub const DIALOG_DANGER: u32 = 0xc24447;
pub const SCRIM: f32 = 0.7; // затемнение под окнами
pub const CONFIRM_IN: std::time::Duration = std::time::Duration::from_millis(140);
pub const SWITCH_MOVE: std::time::Duration = std::time::Duration::from_millis(250);
pub const PAGE_IN: std::time::Duration = std::time::Duration::from_millis(320); // подстраница въезжает справа

// Размеры деталей.
pub const COLUMN: f32 = 600.0; // колонка карточек в правой панели
pub const SETTING_ROW: f32 = 41.0; // строка карточки и раздела настроек
pub const ROW_INSET: f32 = 14.0; // отступ внутри строки карточки и у её черты
pub const CHAT_ROW: f32 = 70.0;
pub const CHAT_AVATAR: f32 = 50.0;
pub const CAPSULE: f32 = 39.0; // высота капсул шапки, поля ввода и круглых кнопок
pub const TAB_BAR: f32 = 47.0;

/// Размер шрифта: `at_default` пикселей при обычном размере из настроек (16),
/// при другом растёт и уменьшается вместе с ним.
pub fn text(at_default: f32) -> Rems {
    rems(at_default / 16.0)
}
pub const T_MENU: f32 = 13.0;
pub const T_NAME: f32 = 13.0; // имя в списке чатов, полужирный
pub const T_BODY: f32 = 13.0; // превью и текст сообщения
pub const T_TIME: f32 = 11.0;
pub const T_SETTING: f32 = 14.0; // строка настроек
pub const T_TITLE: f32 = 15.0; // заголовок экрана, полужирный
pub const T_SECTION: f32 = 11.0; // заголовок секции: заглавными, серый

// Длительности: по Telegram для macOS — быстро и мягко.
pub const SLIDE: Duration = Duration::from_millis(240); // смена экрана, профиль
pub const BOX: Duration = Duration::from_millis(200); // окна поверх
pub const WRAP: Duration = Duration::from_millis(220); // переезд строк, пилюля нижней панели
pub const FADE: Duration = Duration::from_millis(180); // смена боковой панели
pub const SHORT: Duration = Duration::from_millis(160); // переключатели, вкладки
pub const MENU: Duration = Duration::from_millis(220); // открытие меню, пружина без перелёта
pub const MENU_CLOSE: Duration = Duration::from_millis(160); // закрытие меню: только прозрачность
pub const REACTIONS: Duration = Duration::from_millis(350); // полоса реакций над меню
pub const FOLDER: Duration = Duration::from_millis(170); // смена папки и открытие поиска
pub const TAB: Duration = Duration::from_millis(150); // чаты ↔ настройки в левой колонке
pub const PANEL_SLIDE: Duration = Duration::from_millis(120); // панель эмодзи
pub const REPLY: Duration = Duration::from_millis(130); // поле ввода растёт под цитату
pub const SEND: Duration = Duration::from_millis(200); // поле ввода превращается в пузырь
pub const PHOTO_OPEN: Duration = Duration::from_millis(220);
pub const PHOTO_CLOSE: Duration = Duration::from_millis(180);

/// Пружина без перелёта (ω ≈ 31 за 220 мс): меню и «летящие» переходы.
pub fn ease_spring(t: f32) -> f32 {
    let settled = |t: f32| {
        let x = 6.8 * t;
        1.0 - (1.0 + x) * (-x).exp()
    };
    settled(t.clamp(0.0, 1.0)) / settled(1.0)
}

/// Плавное замедление к концу (anim::easeOutCubic в Telegram).
pub fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_changes_only_the_neutral_colours() {
        assert_eq!(toned(BACKDROP, Tone::Graphite), BACKDROP);
        assert_eq!(toned(BACKDROP, Tone::Black), 0);
        assert_eq!(toned(IN_BG, Tone::Navy), toned(DIALOG_OVER, Tone::Navy));
        assert_eq!((toned(RED, Tone::Navy), toned(FG, Tone::Black)), (RED, FG));
    }

    #[test]
    fn easing_runs_from_zero_to_one() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert!(ease_out_cubic(0.5) > 0.5);
        assert_eq!(ease_spring(0.0), 0.0);
        assert_eq!(ease_spring(1.0), 1.0);
        assert!(ease_spring(0.5) > 0.8 && ease_spring(0.9) < 1.0);
    }
}
