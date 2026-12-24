//! Тема ciel: цвета, скругления и длительности анимаций.

use std::time::Duration;

use gpui_kit::{Hsla, Rgba, rgb};

use crate::extras::Tone;

pub fn c(hex: u32) -> Hsla {
    Hsla::from(Rgba::from(rgb(toned(hex, crate::extras::tone()))))
}

/// Нейтральные цвета палитры в выбранном оттенке; остальные цвета не меняются.
fn toned(hex: u32, tone: Tone) -> u32 {
    // Графит, чёрный, тёмно-синий.
    const NEUTRAL: [(u32, u32, u32); 8] = [
        (BACKDROP, 0x000000, 0x0e1621),
        (PANEL, 0x0b0b0b, 0x17212b),
        (COMPOSE, 0x101010, 0x1b2734),
        (SEARCH_BG, 0x131313, 0x242f3d),
        (DIALOG_OVER, 0x181818, 0x202b36),
        (BORDER, 0x202020, 0x253242),
        (0x303030, 0x222222, 0x2b5278),
        (DIALOG_ACTIVE, 0x2a2a2a, 0x2f4a66),
    ];
    let Some(&(_, black, navy)) = NEUTRAL.iter().find(|(graphite, ..)| *graphite == hex) else { return hex };
    match tone {
        Tone::Graphite => hex,
        Tone::Black => black,
        Tone::Navy => navy,
    }
}

// Палитра как у тёмного Telegram для macOS: нейтральный графит без синевы.
pub const BACKDROP: u32 = 0x141414; // фон окна и ленты
pub const PANEL: u32 = 0x1c1c1c; // боковая панель, карточки, меню
pub const COMPOSE: u32 = 0x1f1f1f; // капсулы шапки и поля ввода
pub const BORDER: u32 = 0x2e2e2e; // тонкая обводка панелей и капсул
pub const SEARCH_BG: u32 = 0x222222;
pub const FG: u32 = 0xf2f2f2;
pub const SUB: u32 = 0x8b8b8b;
pub const DIALOG_OVER: u32 = 0x262626;
pub const DIALOG_ACTIVE: u32 = 0x3b3b3b;
pub const DIALOG_TEXT: u32 = 0x9a9a9a;
pub const IN_BG: u32 = 0x262626;
/// Цвета своих сообщений и включённых кнопок: фон, мелкий текст на нём, основной текст.
/// Первый — графит, как в macOS; остальные светлые, с тёмным текстом.
pub const ACCENTS: [(u32, u32, u32); 7] = [
    (0x303030, 0x8b8b8b, 0xf2f2f2), // графит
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
    if out_dark() { (FG, OUT_FG) } else { (out_bg(), out_fg()) }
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
pub const RED: u32 = 0xe5675c;

pub const R_BOX: f32 = 16.0;
pub const R_PANEL: f32 = 20.0;
pub const R_BUTTON: f32 = 17.0;

// Длительности: по Telegram для macOS — быстро и мягко.
pub const SLIDE: Duration = Duration::from_millis(240); // смена экрана, профиль
pub const BOX: Duration = Duration::from_millis(200); // окна поверх
pub const WRAP: Duration = Duration::from_millis(220); // переезд строк, пилюля нижней панели
pub const FADE: Duration = Duration::from_millis(180); // смена чата и боковой панели
pub const SHORT: Duration = Duration::from_millis(160); // переключатели, вкладки
pub const MENU: Duration = Duration::from_millis(130); // меню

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
    }
}
