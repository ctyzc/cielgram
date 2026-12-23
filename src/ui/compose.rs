//! Помощь при наборе: оформление выделенного (клавиши и меню правой кнопки) и подсказки
//! по `@участнику` и `:эмодзи`.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ops::Range,
};

use gpui_kit::{
    component::input::{self, Input, InputEvent, InputState},
    prelude::FluentBuilder as _,
    *,
};

use super::{Cielgram, mac, motion};
use crate::{
    lang::tr,
    markup::{self, Style},
    model::{ChatKind, Cmd, Mention},
    theme::{self, c},
};

actions!(ciel_compose, [Bold, Italic, Underline, Strike, Mono, Spoiler, Quote, AddLink]);

/// Клавиши оформления, как в Telegram Desktop. Действуют только в поле сообщения.
pub fn bind_keys(cx: &mut App) {
    let at = Some("CielCompose > Input");
    cx.bind_keys([
        KeyBinding::new("ctrl-b", Bold, at),
        KeyBinding::new("ctrl-i", Italic, at),
        KeyBinding::new("ctrl-u", Underline, at),
        KeyBinding::new("ctrl-shift-x", Strike, at),
        KeyBinding::new("ctrl-shift-m", Mono, at),
        KeyBinding::new("ctrl-shift-p", Spoiler, at),
        KeyBinding::new("ctrl-shift-.", Quote, at),
        KeyBinding::new("ctrl-k", AddLink, at),
    ]);
}

pub(super) struct Composer {
    url: Entity<InputState>,
    /// Открыто окно ссылки: какой кусок поля станет ссылкой.
    link: Option<Range<usize>>,
    members: HashMap<i64, Vec<Mention>>,
    asked: HashSet<i64>,
    /// Выбранная строка подсказок и набранное, к которому она относится.
    at: RefCell<(String, usize)>,
    /// Подсказки для этого набранного закрыли клавишей Esc.
    dismissed: Option<String>,
}

impl Composer {
    pub fn new(window: &mut Window, cx: &mut Context<Cielgram>) -> Self {
        let url = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Адрес, например example.com", "Address, for example example.com")));
        cx.subscribe_in(&url, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.apply_link(window, cx);
            }
        })
        .detach();
        Self { url, link: None, members: HashMap::new(), asked: HashSet::new(), at: Default::default(), dismissed: None }
    }

    pub fn covering(&self) -> bool {
        self.link.is_some()
    }
}

/// Что подставить и как это показать.
#[derive(Clone)]
struct Suggestion {
    insert: String,
    title: String,
    note: String,
    /// Участник: чей кружок нарисовать.
    who: Option<i64>,
}

/// Недописанное `@имя` или `:слово` прямо перед курсором: где начинается и что набрано.
fn typed_token(value: &str, cursor: usize) -> Option<(usize, &str)> {
    let head = value.get(..cursor)?;
    let start = head.rfind(char::is_whitespace).map_or(0, |i| i + head[i..].chars().next().map_or(1, char::len_utf8));
    let word = &head[start..];
    let wanted = word.starts_with('@') || (word.starts_with(':') && word.chars().count() >= 3 && word.chars().skip(1).all(|c| c.is_alphabetic() || c == '_'));
    wanted.then_some((start, word))
}

fn matching_members(list: &[Mention], prefix: &str) -> Vec<Suggestion> {
    let prefix = prefix.to_lowercase();
    let starts = |s: &str| s.to_lowercase().starts_with(&prefix);
    list.iter()
        .filter(|m| starts(&m.name) || starts(&m.username) || m.name.split_whitespace().any(starts))
        .take(30)
        .map(|m| {
            let insert = if m.username.is_empty() {
                // Без имени пользователя упоминают по имени: ссылкой на человека.
                let name: String = m.name.chars().filter(|c| !matches!(c, '[' | ']')).collect();
                format!("[{name}](tg://user?id={}) ", m.id)
            } else {
                format!("@{} ", m.username)
            };
            let note = if m.username.is_empty() { String::new() } else { format!("@{}", m.username) };
            Suggestion { insert, title: m.name.clone(), note, who: Some(m.id) }
        })
        .collect()
}

fn matching_emoji(prefix: &str) -> Vec<Suggestion> {
    let prefix = prefix.to_lowercase();
    EMOJI
        .split(';')
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let emoji = words.next()?;
            let name = words.find(|w| w.starts_with(&prefix))?;
            Some(Suggestion { insert: format!("{emoji} "), title: format!("{emoji}  :{name}"), note: String::new(), who: None })
        })
        .take(30)
        .collect()
}

impl Cielgram {
    /// Подсказки для того, что сейчас набирается: само набранное, его место и список.
    fn suggestions(&self, cx: &App) -> Option<(Range<usize>, String, Vec<Suggestion>)> {
        let chat = self.selected?;
        let state = self.compose.read(cx);
        if !state.selected_range().is_empty() {
            return None;
        }
        let value = state.value();
        let cursor = state.cursor();
        let (start, word) = typed_token(&value, cursor)?;
        if self.composer.dismissed.as_deref() == Some(word) {
            return None;
        }
        let found = match word.strip_prefix('@') {
            Some(prefix) => matching_members(self.composer.members.get(&chat)?, prefix),
            None => matching_emoji(&word[1..]),
        };
        (!found.is_empty()).then(|| (start..cursor, word.to_string(), found))
    }

    fn picked_row(&self, word: &str, count: usize) -> usize {
        let mut at = self.composer.at.borrow_mut();
        if at.0 != word {
            *at = (word.to_string(), 0);
        }
        at.1.min(count - 1)
    }

    fn insert_suggestion(&mut self, range: Range<usize>, insert: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.compose.update(cx, |s, cx| {
            s.set_selected_range(range, cx);
            s.replace(insert.to_string(), window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    /// Enter или Tab при открытых подсказках подставляет выбранную.
    pub(super) fn accept_suggestion(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((range, word, list)) = self.suggestions(cx) else { return false };
        let row = self.picked_row(&word, list.len());
        self.insert_suggestion(range, &list[row].insert, window, cx);
        true
    }

    fn move_suggestion(&mut self, step: isize, cx: &mut Context<Self>) -> bool {
        let Some((_, word, list)) = self.suggestions(cx) else { return false };
        let row = self.picked_row(&word, list.len()) as isize + step;
        self.composer.at.borrow_mut().1 = row.rem_euclid(list.len() as isize) as usize;
        cx.notify();
        true
    }

    fn format(&mut self, style: Style, window: &mut Window, cx: &mut Context<Self>) {
        self.compose.update(cx, |s, cx| {
            let Some((value, selection)) = markup::toggle(&s.value(), s.selected_range(), style) else { return };
            replace_all(s, value, selection, window, cx);
        });
        cx.notify();
    }

    fn ask_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let range = self.compose.read(cx).selected_range();
        if range.is_empty() {
            return;
        }
        self.composer.link = Some(range);
        self.composer.url.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    fn close_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.link = None;
        self.compose.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    fn apply_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(range) = self.composer.link.clone() else { return };
        let url = self.composer.url.read(cx).value().to_string();
        self.compose.update(cx, |s, cx| {
            if let Some((value, selection)) = markup::link(&s.value(), range, &url) {
                replace_all(s, value, selection, window, cx);
            }
        });
        self.close_link(window, cx);
    }

    /// Поле сообщения с клавишами оформления, меню правой кнопки и управлением подсказками.
    pub(super) fn compose_field(&self, input: Input, cx: &mut Context<Self>) -> Div {
        let state = self.compose.clone();
        let input = input.context_menu(move |menu, _, cx| {
            let capabilities = state.read(cx).context_menu_capabilities();
            let menu = menu
                .menu(tr("Жирный\tCtrl+B", "Bold\tCtrl+B"), Box::new(Bold))
                .menu(tr("Курсив\tCtrl+I", "Italic\tCtrl+I"), Box::new(Italic))
                .menu(tr("Подчёркнутый\tCtrl+U", "Underline\tCtrl+U"), Box::new(Underline))
                .menu(tr("Зачёркнутый\tCtrl+Shift+X", "Strikethrough\tCtrl+Shift+X"), Box::new(Strike))
                .menu(tr("Моноширинный\tCtrl+Shift+M", "Monospace\tCtrl+Shift+M"), Box::new(Mono))
                .menu(tr("Спойлер\tCtrl+Shift+P", "Spoiler\tCtrl+Shift+P"), Box::new(Spoiler))
                .menu(tr("Цитата\tCtrl+Shift+.", "Quote\tCtrl+Shift+."), Box::new(Quote))
                .menu(tr("Ссылка…\tCtrl+K", "Link…\tCtrl+K"), Box::new(AddLink))
                .separator();
            input::default_context_menu(menu, capabilities)
        });
        macro_rules! on {
            ($d:expr, $action:ty, $style:expr) => {
                $d.on_action(cx.listener(|this, _: &$action, window, cx| this.format($style, window, cx)))
            };
        }
        let d = div().key_context("CielCompose").flex_1().min_w_0();
        let d = on!(d, Bold, Style::Bold);
        let d = on!(d, Italic, Style::Italic);
        let d = on!(d, Underline, Style::Underline);
        let d = on!(d, Strike, Style::Strike);
        let d = on!(d, Mono, Style::Code);
        let d = on!(d, Spoiler, Style::Spoiler);
        let d = on!(d, Quote, Style::Quote);
        d.on_action(cx.listener(|this, _: &AddLink, window, cx| this.ask_link(window, cx)))
            .capture_action(cx.listener(|this, _: &input::MoveUp, _, cx| {
                if this.move_suggestion(-1, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &input::MoveDown, _, cx| {
                if this.move_suggestion(1, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &input::IndentInline, window, cx| {
                if this.accept_suggestion(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &input::Escape, _, cx| {
                if let Some((_, word, _)) = this.suggestions(cx) {
                    this.composer.dismissed = Some(word);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(input)
    }

    /// Список подсказок над полем ввода.
    pub(super) fn suggestion_list(&mut self, chat: i64, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Участников спрашиваем, только когда в группе набрали «@».
        let wants_members = {
            let state = self.compose.read(cx);
            let value = state.value();
            typed_token(&value, state.cursor()).is_some_and(|(_, w)| w.starts_with('@'))
        };
        if wants_members
            && self.chats.iter().any(|c| c.id == chat && c.kind == ChatKind::Group)
            && self.composer.asked.insert(chat)
        {
            let _ = self.tg.cmds.send(Cmd::Mentions { chat });
        }
        let (range, word, list) = self.suggestions(cx)?;
        let picked = self.picked_row(&word, list.len());
        // Видно шесть строк вокруг выбранной.
        let first = picked.saturating_sub(5);
        let rows: Vec<_> = list
            .into_iter()
            .enumerate()
            .skip(first)
            .take(6)
            .map(|(i, s)| {
                let picture = s.who.map(|id| {
                    let path = self.avatars.get(&id).filter(|_| !crate::privacy::on()).cloned();
                    mac::avatar(id, &s.title, path, 24.)
                });
                let (range, insert) = (range.clone(), s.insert);
                div()
                    .id(("suggest", i))
                    .flex_none()
                    .px_3()
                    .py(px(5.))
                    .flex()
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .when(i == picked, |d| d.bg(c(theme::DIALOG_ACTIVE)))
                    .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                    .on_click(cx.listener(move |this, _, window, cx| this.insert_suggestion(range.clone(), &insert, window, cx)))
                    .children(picture)
                    .child(div().flex_none().text_sm().child(s.title))
                    .child(div().flex_1().min_w_0().truncate().text_sm().text_color(c(theme::SUB)).child(s.note))
            })
            .collect();
        let card = div()
            .flex()
            .flex_col()
            .py_1()
            .rounded(px(theme::R_BOX))
            .bg(c(theme::COMPOSE))
            .border_1()
            .border_color(c(theme::BORDER))
            .overflow_hidden()
            .children(rows);
        let shown = motion::enter(div().px_3().pb_1().child(card), "suggest-enter", theme::MENU, |el, t| el.opacity(t));
        Some(shown.into_any_element())
    }

    pub(super) fn set_mentions(&mut self, chat: i64, list: Vec<Mention>, cx: &mut Context<Self>) {
        self.composer.members.insert(chat, list);
        cx.notify();
    }

    /// Окно «Ссылка для выделенного».
    pub(super) fn link_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = self.composer.link.as_ref().map(|_| ());
        let (_, shown, open) = self.motion.link.sample("link-dialog", now, theme::BOX, window, cx)?;
        let card = mac::sheet(360.)
            .child(mac::sheet_header(
                tr("Ссылка", "Link"),
                mac::icon_button("link-close", gpui_kit::assets::IconName::Close).on_click(cx.listener(|this, _, window, cx| this.close_link(window, cx))),
            ))
            .child(mac::field(&self.composer.url))
            .child(mac::primary("link-apply", tr("Добавить ссылку", "Add link")).on_click(cx.listener(|this, _, window, cx| this.apply_link(window, cx))));
        let view = deferred(
                mac::overlay_at(card, shown).capture_action(cx.listener(|this, _: &input::Escape, window, cx| {
                    this.close_link(window, cx);
                    cx.stop_propagation();
                })),
            )
            .with_priority(20)
            .into_any_element();
        Some(motion::layer(view, open))
    }
}

/// Заменяет весь текст поля (с отменой по Ctrl+Z) и возвращает выделение на место.
fn replace_all(s: &mut InputState, value: String, selection: Range<usize>, window: &mut Window, cx: &mut Context<InputState>) {
    let all = 0..s.value().len();
    s.set_selected_range(all, cx);
    s.replace(value, window, cx);
    s.set_selected_range(selection, cx);
}

/// Эмодзи и слова, по которым они находятся после двоеточия.
const EMOJI: &str = "😀 grinning улыбка;😃 smile радость;😄 happy весело;😁 grin ухмылка;😆 laughing хохот;😅 sweat неловко;🤣 rofl ржу;😂 joy слезы смех;🙂 slight улыбочка;🙃 upside перевернутый;😉 wink подмигивание;😊 blush румянец;😇 innocent ангел;🥰 love влюблен;😍 heart_eyes глазасердечки;🤩 starstruck восторг;😘 kiss поцелуй;😋 yum вкусно;😛 tongue язык;🤪 zany дурачусь;🤑 money деньги;🤗 hug обнимаю;🤭 oops ой;🤫 shush тихо;🤔 thinking думаю хм;🤐 zipper молчу;🤨 raised бровь;😐 neutral нейтрально;😑 expressionless безэмоций;😶 nomouth безрта;😏 smirk ухмыляюсь;😒 unamused недоволен;🙄 roll закатываю;😬 grimace гримаса;😌 relieved облегчение;😔 pensive грусть;😪 sleepy сонный;😴 sleeping сплю;😷 mask маска;🤒 sick болею;🤮 puke тошнит;🥵 hot жарко;🥶 cold холодно;😵 dizzy кружится;🤯 mindblown взрыв;🥳 party праздник;😎 cool круто;🤓 nerd ботан;🧐 monocle изучаю;😕 confused растерян;😟 worried волнуюсь;😮 open ого;😳 flushed смущен;🥺 pleading прошу;😨 fearful страх;😢 cry плачу;😭 sob рыдаю;😱 scream ужас;😞 disappointed расстроен;😩 weary устал;🥱 yawn зеваю;😤 triumph фырк;😡 rage злой;🤬 swear ругаюсь;😈 devil дьявол;💀 skull череп;💩 poop какашка;🤡 clown клоун;👻 ghost призрак;👽 alien пришелец;🤖 robot робот;👍 thumbsup лайк;👎 thumbsdown дизлайк;👌 ok_hand окей;✌️ victory мир;🤞 crossed удача;🤘 rock рок;👈 left влево;👉 right вправо;👆 up вверх;👇 down вниз;✋ hand рука;👋 wave привет;💪 muscle сила;🙏 pray спасибо;👏 clap аплодисменты;🙌 raise ура;🤝 handshake договорились;👊 fist кулак;👀 eyes глаза;🧠 brain мозг;🤦 facepalm рукалицо;🤷 shrug незнаю;❤️ heart сердце;🧡 orange_heart оранжевое;💛 yellow_heart желтое;💚 green_heart зеленое;💙 blue_heart синее;💜 purple_heart фиолетовое;🖤 black_heart черное;🤍 white_heart белое;💔 broken разбитое;💕 hearts сердечки;🔥 fire огонь;✨ sparkles блестки;⭐ star звезда;💥 boom бум;💯 hundred сто;✅ check галочка готово;❌ cross крестик;❓ question вопрос;❗ exclamation важно;⚠️ warning внимание;🚫 forbidden нельзя;🐶 dog собака пес;🐱 cat кот кошка;🐭 mouse мышь;🐰 rabbit заяц;🦊 fox лиса;🐻 bear медведь;🐼 panda панда;🐸 frog лягушка;🙈 monkey обезьяна;🐧 penguin пингвин;🦉 owl сова;🦄 unicorn единорог;🐝 bee пчела;🐢 turtle черепаха;🌹 rose роза;🌸 flower цветок;🍀 clover клевер;🌙 moon луна;☀️ sun солнце;🌈 rainbow радуга;❄️ snow снег;🍎 apple яблоко;🍌 banana банан;🍓 strawberry клубника;🍕 pizza пицца;🍔 burger бургер;🍟 fries картошка;🍣 sushi суши;🍩 donut пончик;🎂 cake торт;🍫 chocolate шоколад;☕ coffee кофе;🍵 tea чай;🍺 beer пиво;🥂 cheers чокаемся;⚽ soccer футбол;🏀 basketball баскетбол;🎮 game игра;🎲 dice кубик;🎯 target цель;🎸 guitar гитара;🎧 headphones наушники;🎬 movie кино;🚗 car машина;✈️ plane самолет;🚀 rocket ракета;🏠 house дом;🏫 school школа;📱 phone телефон;💻 laptop ноутбук;⏰ alarm будильник;💡 idea идея лампочка;💸 spend траты;🎁 gift подарок;🎉 tada поздравляю;🎈 balloon шарик;📚 books книги уроки;✏️ pencil карандаш;📌 pin булавка;🔒 lock замок;🔑 key ключ";

#[cfg(test)]
mod tests {
    use super::{matching_emoji, matching_members, typed_token};
    use crate::model::Mention;

    #[test]
    fn finds_what_is_being_typed() {
        assert_eq!(typed_token("привет @ан", "привет @ан".len()), Some((13, "@ан")));
        assert_eq!(typed_token("@", 1), Some((0, "@")));
        assert_eq!(typed_token("x :fi", 5), Some((2, ":fi")));
        for quiet in ["a@b", "10:30", ":)", ":f", "слово", "@кто "] {
            assert_eq!(typed_token(quiet, quiet.len()), None, "{quiet}");
        }
    }

    #[test]
    fn suggests_members_and_emoji() {
        let people = [
            Mention { id: 7, name: "Анна Петрова".into(), username: "anya".into() },
            Mention { id: 8, name: "Борис".into(), username: String::new() },
        ];
        assert_eq!(matching_members(&people, "петр")[0].insert, "@anya ");
        assert_eq!(matching_members(&people, "бо")[0].insert, "[Борис](tg://user?id=8) ");
        assert_eq!(matching_members(&people, "").len(), 2);
        assert!(matching_members(&people, "ян").is_empty());
        assert_eq!(matching_emoji("огон")[0].insert, "🔥 ");
    }
}
