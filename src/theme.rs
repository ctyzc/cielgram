//! Тема ciel: цвета, скругления и длительности анимаций.

use std::time::Duration;

use gpui_kit::{Hsla, Rgba, rgb};

pub fn c(hex: u32) -> Hsla {
    Hsla::from(Rgba::from(rgb(hex)))
}

pub const BACKDROP: u32 = 0x090a0d;
pub const PANEL: u32 = 0x121317; // windowBg
pub const COMPOSE: u32 = 0x16171a; // historyComposeAreaBg
pub const FG: u32 = 0xf5f6f9; // windowFg
pub const SUB: u32 = 0x808184; // windowSubTextFg
pub const DIALOG_OVER: u32 = 0x1c1d20; // dialogsBgOver
pub const DIALOG_ACTIVE: u32 = 0x24262c; // dialogsBgActive
pub const DIALOG_TEXT: u32 = 0x8e8f92; // dialogsTextFg
pub const IN_BG: u32 = 0x1c1e23; // msgInBg
pub const OUT_BG: u32 = 0xf5f6f9; // msgOutBg
pub const OUT_FG: u32 = 0x0d0e11; // historyTextOutFg
pub const IN_DATE: u32 = 0x7b7c7f;
pub const OUT_DATE: u32 = 0x6e6f72;
pub const BADGE_MUTED: u32 = 0x505154;
pub const RED: u32 = 0xe5484d;

// Скругления I'Music
pub const R_BUBBLE: f32 = 18.0;
pub const R_BOX: f32 = 20.0;
pub const R_PANEL: f32 = 22.0;
pub const R_BUTTON: f32 = 17.0;

// Длительности: старые значения Telegram → отложенные «плавные» из прошлого треда.
pub const SLIDE: Duration = Duration::from_millis(340); // slideDuration
pub const BOX: Duration = Duration::from_millis(300); // boxDuration
pub const WRAP: Duration = Duration::from_millis(240); // slideWrapDuration
pub const FADE: Duration = Duration::from_millis(280); // fadeWrapDuration, emojiPan*
pub const SHORT: Duration = Duration::from_millis(220); // universalDuration

/// Плавное замедление к концу (anim::easeOutCubic в Telegram).
pub fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn easing_runs_from_zero_to_one() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert!(ease_out_cubic(0.5) > 0.5);
    }
}
