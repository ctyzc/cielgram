//! Панель эмодзи над полем ввода.

use std::rc::Rc;

use gpui_kit::{
    assets::IconName,
    component::Icon,
    prelude::FluentBuilder as _,
    *,
};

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

/// Панель: вкладки сверху и сетка выбранной вкладки с прокруткой.
/// `stickers` рисует вкладку стикеров.
pub fn panel(tab: usize, on_tab: OnTab, on_pick: OnPick, stickers: impl FnOnce() -> AnyElement) -> AnyElement {
    let tab = tab.min(STICKERS);
    // Значки вкладок одноцветные, как в Telegram Desktop; порядок тот же, что в TABS, дальше стикеры.
    let icons = [IconName::FaceSlightlySmiling, IconName::Hand, IconName::Heart, IconName::Cat, IconName::Pizza, IconName::Volleyball, IconName::Sticker];
    let tabs = icons.into_iter().enumerate().map(|(i, icon)| {
        let on_tab = on_tab.clone();
        let color = if i == tab { 0xffffff } else { theme::DIALOG_TEXT };
        cell(("emoji-tab", i))
            .child(drawing(icon).size(px(20.)).text_color(c(color)))
            .when(i == tab, |d| d.bg(c(theme::DIALOG_ACTIVE)))
            .on_click(move |_, _, cx| on_tab(i, cx))
    });
    let body = match TABS.get(tab) {
        Some(list) => {
            let grid = list.split(' ').enumerate().map(|(i, emoji)| {
                let on_pick = on_pick.clone();
                cell(("emoji", i)).child(emoji).on_click(move |_, window, cx| on_pick(emoji, window, cx))
            });
            // Своя прокрутка на каждую вкладку.
            div().id(("emoji-grid", tab)).h(px(200.)).overflow_y_scroll().child(div().flex().flex_wrap().children(grid)).into_any_element()
        }
        None => stickers(),
    };
    div()
        .mx_3()
        .p_2()
        .rounded(px(theme::R_BUTTON))
        .bg(c(theme::COMPOSE))
        .flex()
        .flex_col()
        .gap_1()
        .child(div().flex().gap_1().children(tabs))
        .child(body)
        .into_any_element()
}

/// Значок выбранного в настройках набора.
fn drawing(name: IconName) -> Icon {
    match crate::icons::variant(crate::extras::icons()) {
        Some((prefix, _)) => Icon::default().path(format!("{prefix}{}", name.path())),
        None => Icon::new(name),
    }
}

fn cell(id: (&'static str, usize)) -> Stateful<Div> {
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
}
