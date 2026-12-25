//! Панель эмодзи над полем ввода.

use std::rc::Rc;

use gpui_kit::{
    assets::IconName,
    component::Icon,
    prelude::FluentBuilder as _,
    *,
};

use crate::lang::tr;
use crate::theme::{self, c};

/// Эмодзи вкладки через пробел. Флагов нет: шрифт Windows их не рисует.
const TABS: [&str; 6] = [
    "😀 😃 😄 😁 😆 😅 🤣 😂 🙂 🙃 😉 😊 😇 🥰 😍 🤩 😘 😗 😚 😙 😋 😛 😜 🤪 😝 🤑 🤗 🤭 🤫 🤔 🤐 🤨 😐 😑 😶 😏 😒 🙄 😬 🤥 😌 😔 😪 🤤 😴 😷 🤒 🤕 🤢 🤮 🤧 🥵 🥶 🥴 😵 🤯 🤠 🥳 😎 🤓 🧐 😕 😟 🙁 😮 😯 😲 😳 🥺 😦 😧 😨 😰 😥 😢 😭 😱 😖 😣 😞 😓 😩 😫 🥱 😤 😡 😠 🤬 😈 👿 💀 💩 🤡 👻 👽 🤖",
    "👍 👎 👌 🤌 🤏 ✌️ 🤞 🤟 🤘 🤙 👈 👉 👆 👇 ☝️ ✋ 🤚 🖐️ 🖖 👋 💪 🖕 ✍️ 🙏 👏 🙌 👐 🤲 🤝 👊 ✊ 🤛 🤜 👀 👁️ 👅 👄 🧠 👶 🧒 👦 👧 🧑 👨 👩 🧓 👴 👵 🙋 🤦 🤷 💁 🙅 🙆 🙇 💃 🕺 🚶 🏃",
    "❤️ 🧡 💛 💚 💙 💜 🖤 🤍 🤎 💔 ❣️ 💕 💞 💓 💗 💖 💘 💝 💟 🔥 ✨ 🌟 ⭐ 💫 💥 💢 💦 💨 💤 💯 ✅ ❌ ❓ ❗ ‼️ ⁉️ ⚠️ 🚫 ➕ ➖ ✔️ 🔴 🟠 🟡 🟢 🔵 🟣 ⚫ ⚪",
    "🐶 🐱 🐭 🐹 🐰 🦊 🐻 🐼 🐨 🐯 🦁 🐮 🐷 🐸 🐵 🙈 🙉 🙊 🐔 🐧 🐦 🐤 🦆 🦅 🦉 🦇 🐺 🐗 🐴 🦄 🐝 🐛 🦋 🐌 🐞 🐢 🐍 🐙 🦀 🐠 🐟 🐬 🐳 🌵 🎄 🌲 🌳 🌴 🌱 🍀 🍁 🍂 🌷 🌹 🌸 🌻 🌞 🌝 🌚 🌙 ☀️ ⛅ 🌧️ ⛄ ❄️ 🌈",
    "🍏 🍎 🍐 🍊 🍋 🍌 🍉 🍇 🍓 🍒 🍑 🥭 🍍 🥝 🍅 🥑 🥦 🥒 🌶️ 🌽 🥕 🥔 🍞 🥐 🥖 🧀 🥚 🍳 🥞 🥓 🍗 🍖 🌭 🍔 🍟 🍕 🥪 🌮 🌯 🥗 🍝 🍜 🍲 🍣 🍱 🍚 🍦 🍧 🍨 🍩 🍪 🎂 🍰 🧁 🍫 🍬 🍭 ☕ 🍵 🥤 🍺 🍻 🥂 🍷",
    "⚽ 🏀 🏈 ⚾ 🎾 🏐 🎱 🏓 🏸 🥊 🎮 🕹️ 🎲 🧩 🎯 🎳 🎸 🎹 🥁 🎺 🎧 🎤 🎬 🎨 🚗 🚕 🚌 🏎️ 🚓 🚑 🚒 🚲 🛵 🏍️ ✈️ 🚀 🛸 🚁 ⛵ 🚢 🏠 🏫 🏢 🏰 ⌚ 📱 💻 ⌨️ 🖥️ 📷 📞 📺 ⏰ ⏳ 🔋 💡 🔦 💸 💵 💳 🎁 🎈 🎉 🎊 📚 📖 ✏️ 📌 📎 🔒 🔑 🔨 🛠️",
];

type OnTab = Rc<dyn Fn(usize, &mut App)>;
type OnPick = Rc<dyn Fn(&'static str, &mut Window, &mut App)>;

/// Номер вкладки стикеров: она идёт после эмодзи.
pub const STICKERS: usize = TABS.len();

/// Панель правой колонкой: сверху разделы, посередине сетка, снизу переключатель
/// «Эмодзи / Стикеры». `stickers` рисует вкладку стикеров.
pub fn panel(tab: usize, on_tab: OnTab, on_pick: OnPick, stickers: impl FnOnce() -> AnyElement) -> AnyElement {
    let tab = tab.min(STICKERS);
    // Значки разделов одноцветные; порядок тот же, что в TABS.
    let icons = [IconName::FaceSlightlySmiling, IconName::Hand, IconName::Heart, IconName::Cat, IconName::Pizza, IconName::Volleyball];
    let names = [
        tr("СМАЙЛЫ", "SMILEYS"),
        tr("ЖЕСТЫ И ЛЮДИ", "PEOPLE"),
        tr("СИМВОЛЫ", "SYMBOLS"),
        tr("ЖИВОТНЫЕ И ПРИРОДА", "ANIMALS & NATURE"),
        tr("ЕДА И НАПИТКИ", "FOOD & DRINK"),
        tr("ЗАНЯТИЯ И ПРЕДМЕТЫ", "ACTIVITY & OBJECTS"),
    ];
    let body = match TABS.get(tab) {
        Some(list) => {
            let tabs = icons.into_iter().enumerate().map(|(i, icon)| {
                let on_tab = on_tab.clone();
                let color = if i == tab { theme::FG } else { theme::DIALOG_TEXT };
                div()
                    .id(("emoji-tab", i))
                    .size(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                    .child(drawing(icon).size(px(19.)).text_color(c(color)))
                    .when(i == tab, |d| d.bg(c(theme::DIALOG_ACTIVE)))
                    .on_click(move |_, _, cx| on_tab(i, cx))
            });
            // Восемь столбцов.
            let grid = list.split(' ').enumerate().map(|(i, emoji)| {
                let on_pick = on_pick.clone();
                div()
                    .id(("emoji", i))
                    .w(relative(0.125))
                    .h(px(36.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .text_size(px(22.))
                    .cursor_pointer()
                    .hover(|s| s.bg(c(theme::DIALOG_ACTIVE)))
                    .child(emoji)
                    .on_click(move |_, window, cx| on_pick(emoji, window, cx))
            });
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(div().flex().justify_between().px_1().children(tabs))
                .child(div().px_2().py_1().text_xs().text_color(c(theme::DIALOG_TEXT)).child(names[tab]))
                // Своя прокрутка на каждый раздел; снизу место под переключатель.
                .child(div().id(("emoji-grid", tab)).flex_1().min_h_0().overflow_y_scroll().child(div().flex().flex_wrap().pb(px(56.)).children(grid)))
                .into_any_element()
        }
        None => stickers(),
    };
    let segment = |id: &'static str, label: &'static str, to: usize, on: bool| {
        let on_tab = on_tab.clone();
        div()
            .id(id)
            .px_3()
            .py(px(6.))
            .rounded_full()
            .text_sm()
            .cursor_pointer()
            .when(on, |d| d.bg(c(theme::DIALOG_ACTIVE)))
            .child(label)
            .on_click(move |_, _, cx| on_tab(to, cx))
    };
    let switch = div().absolute().bottom(px(10.)).left_0().w_full().flex().justify_center().child(
        div()
            .p(px(3.))
            .flex()
            .gap_1()
            .rounded_full()
            .bg(c(theme::COMPOSE))
            .border_1()
            .border_color(c(theme::BORDER))
            .occlude()
            .child(segment("panel-emoji", tr("Эмодзи", "Emoji"), 0, tab < STICKERS))
            .child(segment("panel-stickers", tr("Стикеры", "Stickers"), STICKERS, tab == STICKERS)),
    );
    div()
        .size_full()
        .relative()
        .p_2()
        .rounded(px(theme::R_PANEL))
        .bg(c(theme::PANEL))
        .flex()
        .flex_col()
        .child(body)
        .child(switch)
        .into_any_element()
}

/// Сколько эмодзи в тексте, если кроме них ничего нет и их не больше трёх.
pub fn only(text: &str) -> Option<usize> {
    let (mut count, mut joined, mut flag) = (0usize, false, false);
    for ch in text.chars() {
        match ch as u32 {
            // Склейка, вариант начертания, тон кожи и метки флагов букв не добавляют.
            0x200D => joined = true,
            0xFE0F | 0x20E3 | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F => {}
            0x20 | 0x0A => {}
            // Флаг — это две буквы подряд.
            0x1F1E6..=0x1F1FF => {
                if !flag {
                    count += 1;
                }
                flag = !flag;
            }
            0x1F300..=0x1FAFF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0x2300..=0x23FF | 0x203C | 0x2049 => {
                if !std::mem::take(&mut joined) {
                    count += 1;
                }
            }
            _ => return None,
        }
    }
    (1..=3).contains(&count).then_some(count)
}

/// Значок выбранного в настройках набора.
fn drawing(name: IconName) -> Icon {
    match crate::icons::variant(crate::extras::icons()) {
        Some((prefix, _)) => Icon::default().path(format!("{prefix}{}", name.path())),
        None => Icon::new(name),
    }
}

#[cfg(test)]
mod tests {
    use super::only;

    #[test]
    fn only_a_few_emoji_are_shown_big() {
        assert_eq!(only("😂"), Some(1));
        assert_eq!(only("❤️👍🏽"), Some(2));
        assert_eq!(only("👨‍👩‍👧 🇷🇺 🔥"), Some(3));
        assert_eq!(only("😀😀😀😀"), None);
        assert_eq!(only("ок 👍"), None);
        assert_eq!(only("123"), None);
        assert_eq!(only(""), None);
    }
}
