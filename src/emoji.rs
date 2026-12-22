//! Панель эмодзи над полем ввода.

use std::rc::Rc;

use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::theme::{self, c};

/// Значок вкладки и её эмодзи через пробел. Флагов нет: шрифт Windows их не рисует.
const TABS: [(&str, &str); 6] = [
    ("😀", "😀 😃 😄 😁 😆 😅 🤣 😂 🙂 🙃 😉 😊 😇 🥰 😍 🤩 😘 😗 😚 😙 😋 😛 😜 🤪 😝 🤑 🤗 🤭 🤫 🤔 🤐 🤨 😐 😑 😶 😏 😒 🙄 😬 🤥 😌 😔 😪 🤤 😴 😷 🤒 🤕 🤢 🤮 🤧 🥵 🥶 🥴 😵 🤯 🤠 🥳 😎 🤓 🧐 😕 😟 🙁 😮 😯 😲 😳 🥺 😦 😧 😨 😰 😥 😢 😭 😱 😖 😣 😞 😓 😩 😫 🥱 😤 😡 😠 🤬 😈 👿 💀 💩 🤡 👻 👽 🤖"),
    ("👍", "👍 👎 👌 🤌 🤏 ✌️ 🤞 🤟 🤘 🤙 👈 👉 👆 👇 ☝️ ✋ 🤚 🖐️ 🖖 👋 💪 🖕 ✍️ 🙏 👏 🙌 👐 🤲 🤝 👊 ✊ 🤛 🤜 👀 👁️ 👅 👄 🧠 👶 🧒 👦 👧 🧑 👨 👩 🧓 👴 👵 🙋 🤦 🤷 💁 🙅 🙆 🙇 💃 🕺 🚶 🏃"),
    ("❤️", "❤️ 🧡 💛 💚 💙 💜 🖤 🤍 🤎 💔 ❣️ 💕 💞 💓 💗 💖 💘 💝 💟 🔥 ✨ 🌟 ⭐ 💫 💥 💢 💦 💨 💤 💯 ✅ ❌ ❓ ❗ ‼️ ⁉️ ⚠️ 🚫 ➕ ➖ ✔️ 🔴 🟠 🟡 🟢 🔵 🟣 ⚫ ⚪"),
    ("🐱", "🐶 🐱 🐭 🐹 🐰 🦊 🐻 🐼 🐨 🐯 🦁 🐮 🐷 🐸 🐵 🙈 🙉 🙊 🐔 🐧 🐦 🐤 🦆 🦅 🦉 🦇 🐺 🐗 🐴 🦄 🐝 🐛 🦋 🐌 🐞 🐢 🐍 🐙 🦀 🐠 🐟 🐬 🐳 🌵 🎄 🌲 🌳 🌴 🌱 🍀 🍁 🍂 🌷 🌹 🌸 🌻 🌞 🌝 🌚 🌙 ☀️ ⛅ 🌧️ ⛄ ❄️ 🌈"),
    ("🍕", "🍏 🍎 🍐 🍊 🍋 🍌 🍉 🍇 🍓 🍒 🍑 🥭 🍍 🥝 🍅 🥑 🥦 🥒 🌶️ 🌽 🥕 🥔 🍞 🥐 🥖 🧀 🥚 🍳 🥞 🥓 🍗 🍖 🌭 🍔 🍟 🍕 🥪 🌮 🌯 🥗 🍝 🍜 🍲 🍣 🍱 🍚 🍦 🍧 🍨 🍩 🍪 🎂 🍰 🧁 🍫 🍬 🍭 ☕ 🍵 🥤 🍺 🍻 🥂 🍷"),
    ("⚽", "⚽ 🏀 🏈 ⚾ 🎾 🏐 🎱 🏓 🏸 🥊 🎮 🕹️ 🎲 🧩 🎯 🎳 🎸 🎹 🥁 🎺 🎧 🎤 🎬 🎨 🚗 🚕 🚌 🏎️ 🚓 🚑 🚒 🚲 🛵 🏍️ ✈️ 🚀 🛸 🚁 ⛵ 🚢 🏠 🏫 🏢 🏰 ⌚ 📱 💻 ⌨️ 🖥️ 📷 📞 📺 ⏰ ⏳ 🔋 💡 🔦 💸 💵 💳 🎁 🎈 🎉 🎊 📚 📖 ✏️ 📌 📎 🔒 🔑 🔨 🛠️"),
];

type OnTab = Rc<dyn Fn(usize, &mut App)>;
type OnPick = Rc<dyn Fn(&'static str, &mut Window, &mut App)>;

/// Панель: вкладки сверху и сетка выбранной вкладки с прокруткой.
pub fn panel(tab: usize, on_tab: OnTab, on_pick: OnPick) -> AnyElement {
    let tab = tab.min(TABS.len() - 1);
    let tabs = TABS.iter().enumerate().map(|(i, (icon, _))| {
        let on_tab = on_tab.clone();
        cell(("emoji-tab", i), icon)
            .when(i == tab, |d| d.bg(c(theme::DIALOG_ACTIVE)))
            .on_click(move |_, _, cx| on_tab(i, cx))
    });
    let grid = TABS[tab].1.split(' ').enumerate().map(|(i, emoji)| {
        let on_pick = on_pick.clone();
        cell(("emoji", i), emoji).on_click(move |_, window, cx| on_pick(emoji, window, cx))
    });
    div()
        .mx_3()
        .p_2()
        .rounded(px(theme::R_BUTTON))
        .bg(c(theme::COMPOSE))
        .flex()
        .flex_col()
        .gap_1()
        .child(div().flex().gap_1().children(tabs))
        // Своя прокрутка на каждую вкладку.
        .child(div().id(("emoji-grid", tab)).h(px(200.)).overflow_y_scroll().child(div().flex().flex_wrap().children(grid)))
        .into_any_element()
}

fn cell(id: (&'static str, usize), emoji: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(36.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .text_xl()
        .cursor_pointer()
        .hover(|s| s.bg(c(theme::DIALOG_ACTIVE)))
        .child(emoji)
}
