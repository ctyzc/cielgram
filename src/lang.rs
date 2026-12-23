//! Язык интерфейса: русский или английский. Обе строки лежат рядом, там, где показываются.

/// Строка на выбранном языке.
pub fn tr(ru: &'static str, en: &'static str) -> &'static str {
    if crate::settings::english() { en } else { ru }
}

/// То же для строк с подстановками.
macro_rules! tf {
    ($ru:literal, $en:literal $(, $($arg:tt)*)?) => {
        if crate::settings::english() { format!($en $(, $($arg)*)?) } else { format!($ru $(, $($arg)*)?) }
    };
}
