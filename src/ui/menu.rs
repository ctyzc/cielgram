//! Все меню окна в стиле macOS: сообщения, чата, папки, архива, вложения, истории, отправки, скрепки
//! и поля ввода.
//! Один вид, одно появление и закрытие, положение у края окна и управление с клавиатуры.

use std::rc::Rc;

use gpui_kit::{assets::IconName, component::input, prelude::FluentBuilder as _, *};

use super::{Cielgram, archive, beside, mac, motion, save_to_downloads, photo_stem};
use crate::{
    lang::tr,
    markup::Style,
    model::{ChatKind, Cmd, MediaKind, Msg},
    theme::{self, c},
};

/// Поля панели сбоку и сверху (вместе с зазором строки выходит те же пять точек).
const PAD: f32 = 5.;
const PAD_Y: f32 = 4.;
/// Отступ от краёв окна.
const EDGE: f32 = 8.;
/// На столько левее меню начинается полоса реакций.
const BAR_LEFT: f32 = 112.;
/// Масштаб, с которого меню вырастает, и на каком расстоянии от угла лежит точка роста.
const FROM: f32 = 0.5;
const ORIGIN: f32 = 16.;

/// Точки макета: растут вместе с размером шрифта из настроек и с самим меню при открытии.
fn r(points: f32) -> Rems {
    rems(points / 16.)
}

/// Насколько меню выросло через `ms` после начала открытия.
fn grown(ms: f32) -> f32 {
    theme::ease_spring(ms / theme::MENU.as_millis() as f32)
}

/// Ширина панели по содержимому, с запасом: по ней решается только, куда открыть подменю.
fn width_of<'a>(items: impl Iterator<Item = &'a Entry>) -> f32 {
    items.map(|e| 72. + 7.5 * e.label.chars().count() as f32 + if e.hint.is_empty() { 0. } else { 92. }).fold(0., f32::max)
}

/// Какое меню открыто.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Which {
    Message(i32),
    Chat(i64),
    ArchiveRow,
    Folder(usize),
    Shared(i32),
    Story(i64),
    Send(i64),
    Attach,
    Input,
}

type Action = Rc<dyn Fn(&mut Cielgram, &mut Window, &mut Context<Cielgram>)>;

pub(super) struct Entry {
    icon: IconName,
    label: SharedString,
    danger: bool,
    action: Option<Action>,
    sub: Vec<Entry>,
    /// Сочетание клавиш справа.
    hint: &'static str,
    /// Черта над пунктом в подменю.
    line: bool,
    /// Вместо значка — аватар чата: номер, имя и картинка.
    face: Option<(i64, String, Option<std::path::PathBuf>)>,
}

/// Меню — группы пунктов, между группами черта.
type Groups = Vec<Vec<Entry>>;

fn entry(icon: IconName, label: impl Into<SharedString>, action: impl Fn(&mut Cielgram, &mut Window, &mut Context<Cielgram>) + 'static) -> Entry {
    Entry { icon, label: label.into(), danger: false, action: Some(Rc::new(action)), sub: Vec::new(), hint: "", line: false, face: None }
}

/// Черта над пунктом — для подменю, где групп нет.
fn lined(mut e: Entry) -> Entry {
    e.line = true;
    e
}

fn danger(mut e: Entry) -> Entry {
    e.danger = true;
    e
}

fn submenu(icon: IconName, label: impl Into<SharedString>, sub: Vec<Entry>) -> Entry {
    Entry { icon, label: label.into(), danger: false, action: None, sub, hint: "", line: false, face: None }
}


/// Подсветка: одна на мышь и клавиатуру, как в macOS.
#[derive(Default)]
pub(super) struct Cursor {
    of: Option<(Which, Point<Pixels>)>,
    row: Option<usize>,
    /// Подсвеченный пункт подменю строки `row`.
    sub: Option<usize>,
}

impl Cursor {
    /// Открылось другое меню — подсветка с начала.
    pub(super) fn follow(&mut self, now: Option<(Which, Point<Pixels>)>) {
        if now.is_some() && now != self.of {
            (self.row, self.sub) = (None, None);
        }
        self.of = now;
    }
}

/// Соседний пункт по кругу.
fn step(at: Option<usize>, by: isize, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match at {
        Some(i) => (i as isize + by).rem_euclid(len as isize) as usize,
        None if by > 0 => 0,
        None => len - 1,
    })
}

/// Материал меню: заливка, кромка и широкая слабая тень.
pub(super) fn surface() -> Div {
    let shadow = BoxShadow {
        color: hsla(0., 0., 0., 0.35),
        offset: point(px(0.), px(8.)),
        blur_radius: px(24.),
        spread_radius: px(0.),
        inset: false,
    };
    div().bg(c(theme::MENU_BG)).border_1().border_color(c(theme::MENU_EDGE)).shadow(vec![shadow])
}

/// Меню растёт целиком, вместе с буквами: всё внутри задано в `rem`, а он здесь уменьшен.
struct Scaled {
    child: AnyElement,
    scale: f32,
}

impl Scaled {
    fn rem(&self, window: &Window) -> Option<Pixels> {
        (self.scale < 1.).then(|| window.rem_size() * self.scale)
    }
}

impl Element for Scaled {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let rem = self.rem(window);
        (window.with_rem_size(rem, |window| self.child.request_layout(window, cx)), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        let rem = self.rem(window);
        window.with_rem_size(rem, |window| {
            self.child.prepaint(window, cx);
        });
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        let rem = self.rem(window);
        window.with_rem_size(rem, |window| self.child.paint(window, cx));
    }
}

impl Cielgram {
    /// Что открыто сейчас и где.
    pub(super) fn popup(&self) -> Option<(Which, Point<Pixels>)> {
        self.menu
            .map(|(id, at)| (Which::Message(id), at))
            .or_else(|| self.chat_menu.map(|(id, at)| (if id == archive::ROW_MENU { Which::ArchiveRow } else { Which::Chat(id) }, at)))
            .or_else(|| self.folder_menu.map(|(i, at)| (Which::Folder(i), at)))
            .or_else(|| self.shared_menu.filter(|_| self.info_open && !self.settings_open).map(|(id, at)| (Which::Shared(id), at)))
            .or_else(|| self.stories.menu.map(|(id, at)| (Which::Story(id), at)))
            .or_else(|| self.schedule.menu.map(|(id, at)| (Which::Send(id), at)))
            .or_else(|| self.polls.attach.map(|at| (Which::Attach, at)))
            .or_else(|| self.input_menu.map(|at| (Which::Input, at)))
    }

    pub(super) fn close_popups(&mut self, cx: &mut Context<Self>) {
        self.close_menu(cx);
        self.chat_menu = None;
        self.folder_menu = None;
        self.shared_menu = None;
        self.stories.menu = None;
        self.schedule.menu = None;
        self.polls.attach = None;
        self.input_menu = None;
        cx.notify();
    }

    fn entries(&self, which: Which, cx: &App) -> Groups {
        let mut groups = match which {
            Which::Message(id) => self.message_entries(id),
            Which::Chat(chat) => self.chat_entries(chat),
            Which::ArchiveRow => self.archive_entries(),
            Which::Folder(i) => self.folder_entries(i),
            Which::Shared(id) => vec![vec![entry(IconName::MessageSquare, tr("Показать в чате", "Show in chat"), move |this, window, cx| {
                this.show_in_chat(id, window, cx)
            })]],
            Which::Story(peer) => self.story_entries(peer),
            Which::Send(chat) => self.send_entries(chat),
            Which::Attach => vec![vec![
                entry(IconName::Image, tr("Фото или файл", "Photo or file"), |this, window, cx| this.pick_files(window, cx)),
                entry(IconName::ListChecks, tr("Опрос", "Poll"), |this, window, cx| this.open_poll_form(window, cx)),
            ]],
            Which::Input => self.input_entries(cx),
        };
        groups.retain(|g| !g.is_empty());
        groups
    }

    /// Меню поля сообщения: правка текста и оформление выделенного.
    fn input_entries(&self, cx: &App) -> Groups {
        let Some(input) = self.menu_input.clone() else { return Vec::new() };
        let writing = input == self.compose;
        let state = input.read(cx);
        let (selected, empty) = (!state.selected_range().is_empty(), state.value().is_empty());
        // Действие уходит в поле ввода, поэтому сначала возвращаем ему клавиши.
        let edit = |icon, label: &str, hint: &'static str, action: fn() -> Box<dyn gpui_kit::Action>| {
            let input = input.clone();
            let mut e = entry(icon, label.to_string(), move |_, window, cx| {
                input.update(cx, |s, cx| s.focus(window, cx));
                window.dispatch_action(action(), cx);
            });
            e.hint = hint;
            e
        };
        let mut text = Vec::new();
        if selected {
            text.push(edit(IconName::Scissors, tr("Вырезать", "Cut"), "Ctrl+X", || Box::new(input::Cut)));
            text.push(edit(IconName::Copy, tr("Копировать", "Copy"), "Ctrl+C", || Box::new(input::Copy)));
        }
        text.push(edit(IconName::ClipboardPaste, tr("Вставить", "Paste"), "Ctrl+V", || Box::new(input::Paste)));
        if !empty {
            text.push(edit(IconName::TextCursor, tr("Выбрать всё", "Select All"), "Ctrl+A", || Box::new(input::SelectAll)));
        }
        let style = |icon, label: &str, hint: &'static str, style: Style| {
            let mut e = entry(icon, label.to_string(), move |this, window, cx| {
                this.compose.update(cx, |s, cx| s.focus(window, cx));
                this.format(style, window, cx);
            });
            e.hint = hint;
            e
        };
        // Оформление есть только у сообщения.
        let format = (selected && writing).then(|| {
            let mut link = entry(IconName::Link, tr("Ссылка…", "Link…"), |this, window, cx| this.ask_link(window, cx));
            link.hint = "Ctrl+K";
            submenu(IconName::Type, tr("Оформление", "Formatting"), vec![
                style(IconName::Bold, tr("Жирный", "Bold"), "Ctrl+B", Style::Bold),
                style(IconName::Italic, tr("Курсив", "Italic"), "Ctrl+I", Style::Italic),
                style(IconName::Underline, tr("Подчёркнутый", "Underline"), "Ctrl+U", Style::Underline),
                style(IconName::Strikethrough, tr("Зачёркнутый", "Strikethrough"), "Ctrl+Shift+X", Style::Strike),
                style(IconName::Code, tr("Моноширинный", "Monospace"), "Ctrl+Shift+M", Style::Code),
                style(IconName::EyeOff, tr("Спойлер", "Spoiler"), "Ctrl+Shift+P", Style::Spoiler),
                style(IconName::Quote, tr("Цитата", "Quote"), "Ctrl+Shift+.", Style::Quote),
                link,
            ])
        });
        vec![text, format.into_iter().collect()]
    }

    fn message_entries(&self, id: i32) -> Groups {
        let Some(m) = self.shown.borrow().iter().find(|x| x.id == id).cloned() else { return Vec::new() };
        let copy = |text: String| entry(IconName::Copy, tr("Копировать текст", "Copy text"), move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        });
        let history = (!m.history.is_empty())
            .then(|| entry(IconName::Clock, tr("История изменений", "Edit history"), move |this, _, _| this.open_edit_history(id)));
        if m.deleted {
            return vec![
                std::iter::once(copy(m.text.clone())).chain(history).collect(),
                vec![danger(entry(IconName::Trash, tr("Убрать из переписки", "Remove from chat"), move |this, _, cx| this.drop_deleted(id, cx)))],
            ];
        }
        let is_pinned = self.selected.and_then(|c| self.pinned.get(&c)).is_some_and(|p| p.id == id);
        // Группы и порядок как в macOS: ответ, текст, действия с сообщением, удаление.
        let mut first = Vec::new();
        // На сообщения из старой группы (до преобразования в супергруппу) ответить нельзя.
        if !crate::migrated::is_old(id) {
            first.push(entry(IconName::Reply, tr("Ответить", "Reply"), move |this, window, cx| {
                this.end_edit(window, cx);
                this.reply = Some(id);
            }));
        }
        let mut content = Vec::new();
        if !m.text.is_empty() {
            let text = m.text.clone();
            content.push(entry(IconName::Languages, self.translate_label(&m), move |this, _, cx| {
                if let Some(chat) = this.selected {
                    this.translate_click(chat, id, &text, cx);
                }
            }));
            content.push(copy(m.text.clone()));
        }
        content.extend(self.copy_photo_entry(&m));
        content.extend(self.save_entry(&m));
        content.extend(history);
        let (pin_icon, pin_label) = if is_pinned { (IconName::PinOff, tr("Открепить", "Unpin")) } else { (IconName::Pin, tr("Закрепить", "Pin")) };
        let mut acts = Vec::new();
        if m.outgoing && m.can_edit() {
            let text = crate::markup::unparse(&m.text, &m.spans);
            acts.push(entry(IconName::Pencil, tr("Изменить", "Edit"), move |this, window, cx| {
                this.reply = None;
                this.begin_edit(id, text.clone(), window, cx);
            }));
        }
        acts.push(entry(pin_icon, pin_label, move |this, _, _| {
            if let Some(chat) = this.selected {
                let _ = this.tg.cmds.send(Cmd::Pin { chat, id, pin: !is_pinned });
            }
        }));
        acts.push(self.forward_entry(id));
        acts.push(entry(IconName::CircleCheck, tr("Выбрать", "Select"), move |this, window, cx| {
            this.end_edit(window, cx);
            this.start_selection(id, cx);
        }));
        let polls: Vec<Entry> = self
            .poll_actions(&m)
            .into_iter()
            .map(|(key, label, action)| {
                let icon = if key.ends_with("stop") { IconName::CircleStop } else { IconName::Undo2 };
                entry(icon, label, move |this, _, _| this.poll_action(action, id))
            })
            .collect();
        let delete = m.outgoing.then(|| {
            danger(entry(IconName::Trash, tr("Удалить", "Delete"), move |this, _, _| {
                if let Some(chat) = this.selected {
                    this.ask_delete(chat, vec![id]);
                }
            }))
        });
        acts.extend(polls);
        let read = self.read_date.filter(|(chat, msg, _)| Some(*chat) == self.selected && *msg == id).map(|(_, _, date)| {
            let words = crate::schedule::when(crate::schedule::local(date), crate::schedule::local(crate::schedule::now()));
            let mut row = entry(IconName::CheckCheck, words, |_, _, _| {});
            row.action = None;
            row
        });
        vec![first, content, acts, read.into_iter().collect(), delete.into_iter().collect()]
    }

    fn copy_photo_entry(&self, m: &Msg) -> Option<Entry> {
        let info = m.media.as_ref().filter(|i| i.kind == MediaKind::Photo)?;
        let key = (m.chat_id, m.id);
        let st = self.media.borrow();
        let path = st.done.get(&key).or_else(|| st.previews.get(&key))?.clone();
        let _ = info;
        Some(entry(IconName::Images, tr("Копировать фото", "Copy photo"), move |_, _, cx| {
            let path = path.clone();
            cx.spawn(async move |this, cx| {
                let ready = cx.background_executor().spawn(async move { crate::clipboard_image::prepare(&path) }).await;
                this.update(cx, |this, cx| {
                    if !ready.is_some_and(|p| crate::clipboard_image::put(&p)) {
                        this.error = Some(tr("Не удалось скопировать фото", "Could not copy the photo").into());
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }))
    }

    /// «Переслать»: недавние чаты прямо в подменю, «Ещё…» открывает окно со всеми.
    fn forward_entry(&self, id: i32) -> Entry {
        let hidden = crate::privacy::on();
        let own = |ch: &&crate::model::Chat| self.schedule.own.contains(&ch.id);
        let saved = self.chats.iter().filter(own);
        let recent = self.chats.iter().filter(|ch| !own(ch) && !ch.archived);
        let mut sub: Vec<Entry> = saved
            .chain(recent)
            .take(8)
            .map(|ch| {
                let to = ch.id;
                let name = crate::privacy::chat_name(hidden, ch);
                let mut e = entry(IconName::Forward, name.clone(), move |this, window, cx| {
                    let Some(from) = this.selected else { return };
                    let _ = this.dispatch(Cmd::Forward { from, to, id });
                    this.open_chat(to, window, cx);
                });
                e.face = Some((to, name, self.avatars.get(&to).filter(|_| !hidden).cloned()));
                e
            })
            .collect();
        let more = move |this: &mut Cielgram, window: &mut Window, cx: &mut Context<Cielgram>| {
            let Some(chat) = this.selected else { return };
            this.selection.borrow_mut().forward.clear();
            this.forwarding = Some((chat, id));
            this.forward_search.update(cx, |s, cx| {
                s.set_value("", window, cx);
                // Фокус в поиск: сразу можно набирать, и Esc доходит до окна.
                s.focus(window, cx);
            });
        };
        sub.push(lined(entry(IconName::Ellipsis, tr("Ещё…", "More…"), more)));
        // Щелчок по самой строке, как раньше, открывает окно.
        let mut row = entry(IconName::Forward, tr("Переслать", "Forward"), more);
        row.sub = sub;
        row
    }

    /// «Сохранить»: единственный путь, которым фото попадает в папки пользователя. Картинка-файл,
    /// которую не показываем в ленте (GIF, HEIC, очень большая), после открытия тоже лежит в кэше.
    fn save_entry(&self, m: &Msg) -> Option<Entry> {
        let info = m.media.as_ref()?;
        let key = (m.chat_id, m.id);
        let path = {
            let st = self.media.borrow();
            match info.kind {
                MediaKind::Photo => st.previews.get(&key).or_else(|| st.done.get(&key)),
                MediaKind::File => st.done.get(&key).filter(|p| p.starts_with(std::env::temp_dir())),
                _ => None,
            }
            .cloned()?
        };
        let stem = photo_stem(&info.label);
        Some(entry(IconName::Download, tr("Сохранить", "Save"), move |this, _, _| {
            if let Err(e) = save_to_downloads(&path, &stem) {
                this.error = Some(tf!("Не удалось сохранить: {e}", "Could not save: {e}"));
            }
        }))
    }

    fn chat_entries(&self, chat: i64) -> Groups {
        let Some(ch) = self.chats.iter().find(|c| c.id == chat) else { return Vec::new() };
        let unread = ch.unread > 0 || ch.unread_mark;
        let mut main = Vec::new();
        // Внутри папки закрепление своё и на общий список не влияет.
        let own = self.folder.checked_sub(1).and_then(|i| self.folders.get(i));
        let pinned = own.map_or(ch.pinned, |f| f.pinned.contains(&chat));
        let folder = own.map(|f| f.id);
        let (icon, label) = if pinned { (IconName::PinOff, tr("Открепить", "Unpin")) } else { (IconName::Pin, tr("Закрепить", "Pin")) };
        main.push(entry(icon, label, move |this, _, _| {
            let on = !pinned;
            match folder {
                Some(folder) => {
                    if let Some(f) = this.folders.iter_mut().find(|f| f.id == folder) {
                        f.set_pin(chat, on);
                    }
                    this.send_cmd(Cmd::PinInFolder { folder, chat, on });
                }
                None => this.send_cmd(Cmd::PinChat { chat, on }),
            }
        }));
        if ch.muted {
            main.push(entry(IconName::Bell, tr("Включить звук", "Unmute"), move |this, _, _| this.send_cmd(Cmd::Mute { chat, on: false })));
        } else {
            let term = |label: &str, seconds: i32| {
                entry(IconName::Clock, label.to_string(), move |this, _, _| this.send_cmd(Cmd::MuteFor { chat, seconds }))
            };
            main.push(submenu(IconName::BellOff, tr("Выключить звук", "Mute"), vec![
                term(tr("На 1 час", "For 1 hour"), 3600),
                term(tr("На 8 часов", "For 8 hours"), 8 * 3600),
                term(tr("На 1 день", "For 1 day"), 86_400),
                term(tr("На 3 дня", "For 3 days"), 3 * 86_400),
                lined(entry(IconName::CalendarClock, tr("До даты…", "Mute until…"), move |this, window, cx| this.mute_until(chat, window, cx))),
                entry(IconName::BellOff, tr("Навсегда", "Forever"), move |this, _, _| this.send_cmd(Cmd::Mute { chat, on: true })),
            ]));
        }
        // В режиме призрака отметка о прочтении не уходит: не предлагаем действие, которое не сработает.
        if !(crate::settings::ghost() && ch.unread > 0) {
            let (icon, label) = if unread {
                (IconName::MessageSquare, tr("Отметить прочитанным", "Mark as read"))
            } else {
                (IconName::MessageSquareDot, tr("Отметить непрочитанным", "Mark as unread"))
            };
            main.push(entry(icon, label, move |this, _, _| {
                // «Прочитано» снимает и счётчик, и ручную пометку.
                if unread {
                    this.send_cmd(Cmd::MarkRead { chat });
                    if let Some(ch) = this.chats.iter_mut().find(|c| c.id == chat) {
                        ch.unread = 0;
                    }
                }
                this.send_cmd(Cmd::MarkUnread { chat, on: !unread });
            }));
        }
        let mut copies = Vec::new();
        if archive::can_archive(ch) {
            let on = !ch.archived;
            let (icon, label) = if on { (IconName::Archive, tr("В архив", "Archive")) } else { (IconName::ArchiveRestore, tr("Вернуть из архива", "Unarchive")) };
            copies.push(entry(icon, label, move |this, _, cx| {
                let text = if on {
                    tr("Чат убран в архив. Чаты без звука остаются там и после новых сообщений.", "Chat archived. Muted chats stay archived when new messages arrive.")
                } else {
                    tr("Чат возвращён из архива", "Chat restored from your archive")
                };
                this.toast(text.into(), cx);
                this.send_cmd(Cmd::Archive { chat, on });
            }));
        }
        if !self.folders.is_empty() {
            let rows = self
                .folders
                .iter()
                .map(|f| {
                    let (folder, inside) = (f.id, f.contains(ch));
                    let mut e = entry(IconName::Folder, f.title.clone(), move |this, _, _| {
                        if let Some(f) = this.folders.iter_mut().find(|f| f.id == folder) {
                            f.set_member(chat, !inside);
                        }
                        this.send_cmd(Cmd::FolderChat { folder, chat, on: !inside });
                    });
                    if inside {
                        e.hint = "✓";
                    }
                    e
                })
                .collect();
            copies.push(submenu(IconName::FolderPlus, tr("Добавить в папку", "Add to folder"), rows));
        }
        if crate::settings::keep_deleted() {
            copies.push(entry(IconName::MessageSquareX, tr("Удалённые сообщения", "Deleted messages"), move |this, _, _| {
                this.show_deleted(chat)
            }));
        }
        copies.push(entry(IconName::Upload, tr("Экспорт чата", "Export chat"), move |this, _, cx| this.open_export(chat, cx)));
        let mut remove = Vec::new();
        // В каналах и темах чистить свою копию Telegram не даёт.
        if ch.kind != ChatKind::Channel && !ch.forum {
            remove.push(danger(entry(IconName::CircleX, tr("Очистить историю", "Clear history"), move |this, _, _| this.ask_cleanup(chat, false))));
        }
        let icon = if matches!(ch.kind, ChatKind::Group | ChatKind::Channel) { IconName::LogOut } else { IconName::Trash };
        remove.push(danger(entry(icon, super::cleanup::remove_label(ch), move |this, _, _| this.ask_cleanup(chat, true))));
        vec![main, copies, remove]
    }

    fn archive_entries(&self) -> Groups {
        let collapsed = !crate::settings::archive_expanded();
        let (icon, label) = if collapsed { (IconName::ChevronDown, tr("Развернуть", "Expand")) } else { (IconName::ChevronUp, tr("Свернуть", "Collapse")) };
        let mut rows = vec![entry(icon, label, move |_, _, _| {
            crate::settings::set_archive_expanded(collapsed);
            crate::settings::save();
        })];
        // В режиме призрака отметки о прочтении не уходят.
        if !crate::settings::ghost() && crate::badges::archive(&self.chats) > 0 {
            rows.push(entry(IconName::CheckCheck, tr("Отметить всё прочитанным", "Mark all as read"), |this, _, _| this.read_archive()));
        }
        vec![rows]
    }

    /// Непрочитанные чаты папки; `0` — «Все чаты».
    fn unread_in_folder(&self, i: usize) -> Vec<i64> {
        let folder = i.checked_sub(1).and_then(|i| self.folders.get(i));
        self.chats
            .iter()
            .filter(|ch| folder.map_or(!ch.archived, |f| f.contains(ch)))
            .filter(|ch| ch.unread > 0 || ch.unread_mark)
            .map(|ch| ch.id)
            .collect()
    }

    /// Есть ли что показать по правой кнопке на папке: пустое меню не открываем.
    pub(super) fn folder_has_menu(&self, i: usize) -> bool {
        !self.folder_entries(i).iter().all(Vec::is_empty)
    }

    fn folder_entries(&self, i: usize) -> Groups {
        // В режиме призрака отметки о прочтении не уходят.
        if crate::settings::ghost() || self.unread_in_folder(i).is_empty() {
            return Vec::new();
        }
        vec![vec![entry(IconName::CheckCheck, tr("Отметить всё прочитанным", "Mark all as read"), move |this, _, _| {
            for chat in this.unread_in_folder(i) {
                let Some(ch) = this.chats.iter_mut().find(|c| c.id == chat) else { continue };
                let (count, mark) = (ch.unread > 0, ch.unread_mark);
                ch.unread = 0;
                if count {
                    this.send_cmd(Cmd::MarkRead { chat });
                }
                if mark {
                    this.send_cmd(Cmd::MarkUnread { chat, on: false });
                }
            }
            crate::tray::badge(crate::badges::total(&this.chats, &this.mentions));
        })]]
    }

    fn story_entries(&self, peer: i64) -> Groups {
        let Some(person) = self.stories.person(peer) else { return Vec::new() };
        let (name, hidden) = (person.name.clone(), person.hidden);
        let (icon, label) = if hidden {
            (IconName::Eye, tf!("Вернуть истории: {name}", "Unhide stories: {name}"))
        } else {
            (IconName::EyeOff, tf!("Скрыть истории: {name}", "Hide stories: {name}"))
        };
        vec![vec![entry(icon, label, move |this, window, cx| this.hide_stories(peer, !hidden, window, cx))]]
    }

    fn send_entries(&self, chat: i64) -> Groups {
        let own = self.schedule.own.contains(&chat);
        let mut rows = Vec::new();
        if !own {
            rows.push(entry(IconName::BellOff, tr("Отправить без звука", "Send without sound"), |this, window, cx| this.send_silently(window, cx)));
        }
        let later = if own { tr("Напомнить", "Set a reminder") } else { tr("Отправить позже", "Schedule message") };
        rows.push(entry(IconName::CalendarClock, later, move |this, window, cx| this.send_later(chat, window, cx)));
        vec![rows]
    }

    pub(super) fn send_cmd(&self, cmd: Cmd) {
        let _ = self.tg.cmds.send(cmd);
    }

    /// Клавиши открытого меню: стрелки, Enter, Esc. `true` — клавиша занята меню.
    pub(super) fn menu_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((which, _)) = self.popup() else { return false };
        if key.modifiers.modified() {
            return false;
        }
        let groups = self.entries(which, cx);
        let rows: Vec<&Entry> = groups.iter().flatten().collect();
        let inside = self.cursor.sub.is_some();
        let sub = self.cursor.row.and_then(|i| rows.get(i)).map_or(&[][..], |e| &e.sub[..]);
        match key.key.as_str() {
            "up" | "down" => {
                let by = if key.key == "up" { -1 } else { 1 };
                if inside {
                    self.cursor.sub = step(self.cursor.sub, by, sub.len());
                } else {
                    self.cursor.row = step(self.cursor.row, by, rows.len());
                }
            }
            "right" if !inside && !sub.is_empty() => self.cursor.sub = Some(0),
            "left" if inside => self.cursor.sub = None,
            "right" | "left" => {}
            "escape" if inside => self.cursor.sub = None,
            "escape" => self.close_popups(cx),
            "enter" | "space" => {
                let action = match self.cursor.sub {
                    Some(i) => sub.get(i).and_then(|e| e.action.clone()),
                    None => self.cursor.row.and_then(|i| rows.get(i)).and_then(|e| e.action.clone()),
                };
                match action {
                    Some(action) => {
                        self.close_popups(cx);
                        action(self, window, cx);
                    }
                    // Enter на строке с подменю открывает его.
                    None if !sub.is_empty() => self.cursor.sub = Some(0),
                    None => {}
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Полоса частых реакций с кнопкой «ещё», а по ней — все разрешённые. `ms` — от начала открытия.
    fn reaction_picker(&self, m: &Msg, ms: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        const WIDE: f32 = 40.;
        let chat = self.menu_chat;
        // Ответ про другой чат сюда не попадает: набор берётся по чату самого меню.
        if self.selected != Some(chat) || m.service.is_some() {
            return None;
        }
        let (quick, all) = crate::reactions::for_message(self.offers.get(&chat)?, &m.reactions);
        if quick.is_empty() {
            return None;
        }
        let expanded = self.menu_expanded;
        let more = !expanded && all.len() > quick.len();
        let shown = if expanded { all } else { quick };
        let id = m.id;
        let count = shown.len();
        // Отсюда расходятся эмодзи и растёт сама полоса.
        let start = shown.iter().position(|e| e == "👍").unwrap_or(count / 2);
        let cells: Vec<AnyElement> = shown
            .into_iter()
            .enumerate()
            .map(|(i, emoji)| {
                let mine = m.reactions.iter().any(|r| r.emoji == emoji && r.mine);
                let face = match crate::reactions::custom_id(&emoji) {
                    Some(n) => match self.media.borrow().emoji.picture(n) {
                        Some(picture) => img(picture).size(r(24.)).object_fit(ObjectFit::Contain).into_any_element(),
                        None => "✨".into_any_element(),
                    },
                    None => emoji.clone().into_any_element(),
                };
                let seen = if expanded { 1. } else { ((ms - 100. - 25. * i.abs_diff(start) as f32) / 60.).clamp(0., 1.) };
                div()
                    .id(("re", i))
                    .flex_none()
                    .w(r(if expanded { 40. } else { 32. }))
                    .h(r(if expanded { 33. } else { 32. }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .text_size(r(19.))
                    .opacity(seen)
                    .when(mine, |d| d.bg(c(theme::MENU_OVER)))
                    .hover(|s| s.bg(c(theme::MENU_OVER)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.react(chat, id, emoji.clone(), mine, expanded);
                        this.close_menu(cx);
                    }))
                    .child(face)
                    .into_any_element()
            })
            .collect();
        if expanded {
            // Таблетка растягивается в панель, первый ряд остаётся на месте.
            let panel = surface()
                .id("re-all")
                .rounded(r(17.))
                .px(r(13.))
                .py(r(8.))
                .flex()
                .flex_wrap()
                .content_start()
                .overflow_y_scroll()
                .children(cells);
            return Some(
                motion::enter(panel, "re-grow", std::time::Duration::from_millis(250), |el, t| el.w(r(316. + 32. * t)).max_h(r(40. + 259. * t)))
                    .into_any_element(),
            );
        }
        let extra = if more { 36. } else { 0. };
        let full = 3. + 40. * count as f32 - 8. + extra + 5.;
        // Фон растёт в обе стороны от одного эмодзи.
        let g = grown((ms - 100.) * 0.9);
        let center = 3. + 40. * start as f32 + 16.;
        let left = (center - WIDE / 2.) * (1. - g);
        let right = center + WIDE / 2. + (full - center - WIDE / 2.) * g;
        let dot = (ms / 100.).clamp(0., 1.);
        Some(
            div()
                .relative()
                .flex_none()
                .w(r(full))
                .h(r(40.))
                .child(div().absolute().right(r(40. - 10. * dot)).top(r(39. - 10. * dot)).size(r(20. * dot)).rounded_full().bg(c(theme::MENU_BG)))
                .when(ms >= 100., |d| d.child(surface().absolute().top_0().left(r(left)).w(r(right - left)).h(r(40.)).rounded_full()))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .h(r(40.))
                        .pl(r(3.))
                        .flex()
                        .items_center()
                        .gap(r(8.))
                        .children(cells)
                        .children(more.then(|| {
                            div()
                                .id("re-more")
                                .flex_none()
                                .ml(r(-2.))
                                .size(r(30.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .bg(c(theme::MENU_OVER))
                                .opacity(((ms - 280.) / 60.).clamp(0., 1.))
                                .child(mac::icon(IconName::ChevronDown, 14., theme::MENU_TEXT).size(r(14.)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.menu_expanded = true;
                                    cx.notify();
                                }))
                        })),
                )
                .into_any_element(),
        )
    }

    fn menu_row(&self, id: ElementId, e: &Entry, lit: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let color = if e.danger { theme::RED } else { theme::MENU_TEXT };
        let mut row = div()
            .id(id)
            .relative()
            .flex_none()
            .h(r(theme::MENU_ROW - 2.))
            .my(r(1.))
            .pl(r(10.))
            .pr(r(9.))
            .flex()
            .items_center()
            .gap(r(8.5))
            .rounded(r(theme::R_MENU_ROW))
            .when(e.action.is_some() || !e.sub.is_empty(), |d| d.cursor_pointer())
            .text_size(r(theme::T_MENU))
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .text_color(c(color))
            .when_lit(lit)
            .child(div().flex_none().size(r(14.)).child(match &e.face {
                Some((id, name, picture)) => mac::avatar(*id, name, picture.clone(), 14.).into_any_element(),
                None => mac::icon(e.icon.clone(), 14., color).size(r(14.)).into_any_element(),
            }))
            .child(div().flex_1().mr(r(12.)).child(e.label.clone()));
        if !e.hint.is_empty() {
            row = row.child(div().flex_none().mr(r(1.)).font_weight(FontWeight::NORMAL).text_color(c(theme::MENU_HINT)).child(e.hint));
        }
        if let Some(action) = e.action.clone() {
            row = row.on_click(cx.listener(move |this, _, window, cx| {
                this.close_popups(cx);
                action(this, window, cx);
            }));
        }
        row
    }

    fn menu_line() -> Div {
        div().flex_none().h(px(1.)).mx(r(9.)).my(r(2.)).bg(c(theme::MENU_LINE))
    }

    /// Панель без пунктов: ширина по самому длинному из них.
    fn menu_panel() -> Div {
        surface().flex_none().px(r(PAD)).py(r(PAD_Y)).rounded(r(theme::R_MENU)).flex().flex_col()
    }

    /// Список пунктов с подменю. `flip` — подменю открывать влево: справа не помещается.
    fn menu_list(&self, groups: &Groups, flip: bool, cx: &mut Context<Self>) -> Div {
        let mut list = Self::menu_panel();
        let mut n = 0;
        for (g, group) in groups.iter().enumerate() {
            if g > 0 {
                list = list.child(Self::menu_line());
            }
            for e in group {
                let i = n;
                n += 1;
                let lit = self.cursor.row == Some(i);
                let mut row = self.menu_row(("menu-item", i).into(), e, lit, cx).on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if this.cursor.row != Some(i) || this.cursor.sub.is_some() {
                        (this.cursor.row, this.cursor.sub) = (Some(i), None);
                        cx.notify();
                    }
                }));
                if !e.sub.is_empty() {
                    row = row.child(div().flex_none().child(mac::icon(IconName::ChevronRight, 12., theme::MENU_HINT).size(r(12.))));
                    if lit {
                        row = row.child(self.submenu_view(i, &e.sub, flip, cx));
                    }
                }
                list = list.child(row);
            }
        }
        list
    }

    fn submenu_view(&self, row: usize, items: &[Entry], flip: bool, cx: &mut Context<Self>) -> Div {
        let mut list = Self::menu_panel().occlude();
        for (i, e) in items.iter().enumerate() {
            let lit = self.cursor.sub == Some(i);
            if e.line {
                list = list.child(Self::menu_line());
            }
            list = list.child(self.menu_row(("menu-sub", i).into(), e, lit, cx).on_mouse_move(cx.listener(move |this, _, _, cx| {
                // Мышь внутри подменю строку не меняет.
                cx.stop_propagation();
                if this.cursor.sub != Some(i) || this.cursor.row != Some(row) {
                    (this.cursor.row, this.cursor.sub) = (Some(row), Some(i));
                    cx.notify();
                }
            })));
        }
        // Нулевая точка у края строки: отсюда `anchored` и ставит подменю, не выпуская из окна.
        let point = div().absolute().top(r(-PAD_Y - 2.)).w_0().h_0();
        let (point, corner) = if flip { (point.left(r(-3.)), Anchor::TopRight) } else { (point.right(r(-3.)), Anchor::TopLeft) };
        point.child(deferred(anchored().anchor(corner).snap_to_window_with_margin(px(EDGE)).child(list)).with_priority(31))
    }

    /// Открытое меню целиком: подложка, закрывающая его по нажатию мимо, и панель у точки `pos`.
    /// `t` — ход открытия (0…1) или то, что осталось от закрытия.
    pub(super) fn popup_view(&self, which: Which, pos: Point<Pixels>, t: f32, open: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let groups = self.entries(which, cx);
        if groups.is_empty() {
            return div().into_any_element();
        }
        // Открытие: растёт из точки и проявляется; закрытие: только гаснет.
        let ms = if open { t * theme::REACTIONS.as_millis() as f32 } else { theme::REACTIONS.as_millis() as f32 };
        let scale = if open { FROM + (1. - FROM) * grown(ms) } else { 1. };
        let alpha = if open { (ms / 60.).min(1.) } else { t };
        let unit = f32::from(window.rem_size()) / 16.;
        let view = window.viewport_size();
        let message = match which {
            Which::Message(id) => self.shown.borrow().iter().find(|x| x.id == id && !x.deleted).cloned(),
            _ => None,
        };
        let reactions = message.and_then(|m| self.reaction_picker(&m, ms, cx));
        let bar = if reactions.is_some() { 50. * unit } else { 0. };
        let has_bar = reactions.is_some();

        let rows = groups.iter().map(Vec::len).sum::<usize>() as f32;
        let height = (2. * PAD_Y + theme::MENU_ROW * rows + 5. * (groups.len() - 1) as f32) * unit + 2.;
        let wide = width_of(groups.iter().flatten()) * unit;
        let widest = groups.iter().flatten().map(|e| width_of(e.sub.iter())).fold(0., f32::max) * unit;
        // Меню сообщения встаёт рядом с пузырём и не закрывает его.
        let outgoing = matches!(which, Which::Message(id) if self.shown.borrow().iter().any(|x| x.id == id && x.outgoing));
        let need = if self.menu_expanded && has_bar {
            size(px(348. * unit), px(300. * unit))
        } else {
            size(px(if has_bar { wide.max(316. * unit) } else { wide }), px(height + bar))
        };
        let beside = match which {
            Which::Message(_) => Some(beside::place(self.menu_bubble, outgoing, pos, need, view)).filter(|p| p.at != pos),
            _ => None,
        };
        // Полоса реакций начинается левее меню, только пока меню стоит у курсора, а не у пузыря.
        let shift = if has_bar && beside.is_none() { BAR_LEFT * unit } else { 0. };
        let right = beside.as_ref().is_some_and(|p| p.right);
        let left = match &beside {
            Some(p) if p.right => f32::from(p.at.x) - wide,
            Some(p) => f32::from(p.at.x),
            None => f32::from(pos.x),
        }
        .min(f32::from(view.width) - wide - EDGE);
        let flip = left + wide + widest + EDGE > f32::from(view.width);

        // Раскрытый набор реакций занимает место действий.
        let list = (!(self.menu_expanded && has_bar)).then(|| self.menu_list(&groups, flip, cx).ml(px(shift)));
        let card = div()
            .flex()
            .flex_col()
            .map(|d| if right { d.items_end() } else { d.items_start() })
            .gap(r(10.))
            .opacity(alpha)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .children(reactions)
            .children(list);
        // Растёт из точки внутри меню, немного в стороне от угла у курсора.
        let inset = px(ORIGIN * unit * (1. - scale));
        let card = Scaled { child: card.into_any_element(), scale };

        let (x, y) = (f32::from(pos.x), f32::from(pos.y));
        // Нет места внизу — меню открывается над курсором.
        let up = y + height + EDGE > f32::from(view.height) && y - height - bar - EDGE > 0.;
        let (corner, at) = match which {
            Which::Message(_) if beside.is_some() => beside.map_or((Anchor::TopLeft, pos), |p| (p.corner, p.at)),
            // Меню отправки и скрепки растут вверх от своей кнопки.
            Which::Send(_) => (Anchor::BottomRight, pos - point(px(0.), px(18.))),
            Which::Attach => (Anchor::BottomLeft, pos - point(px(14.), px(14.))),
            _ if up => (Anchor::BottomLeft, point(px(x + 3. - shift), px(y + 5.))),
            _ => (Anchor::TopLeft, point(px(x + 3. - shift), px(y - 5. - bar))),
        };
        let card = match corner {
            Anchor::BottomRight | Anchor::TopRight => div().pr(inset).child(card),
            _ => div().pl(inset + px(shift * (1. - scale))).child(card),
        };
        deferred(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close_popups(cx)))
                .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| this.close_popups(cx)))
                .child(anchored().anchor(corner).position(at).snap_to_window_with_margin(px(EDGE)).child(card)),
        )
        .with_priority(30)
        .into_any_element()
    }
}

trait Lit {
    fn when_lit(self, lit: bool) -> Self;
}

impl Lit for Stateful<Div> {
    fn when_lit(self, lit: bool) -> Self {
        if lit { self.bg(c(theme::MENU_OVER)) } else { self }
    }
}

#[cfg(test)]
mod tests {
    use super::{grown, step};

    #[test]
    fn the_menu_grows_without_overshooting() {
        assert_eq!(grown(0.), 0.);
        assert!(grown(83.) > 0.6 && grown(83.) < 0.8);
        assert!((0..300).map(|ms| grown(ms as f32)).is_sorted());
        assert_eq!(grown(220.), 1.);
    }

    #[test]
    fn arrows_go_round() {
        assert_eq!(step(None, 1, 3), Some(0));
        assert_eq!(step(None, -1, 3), Some(2));
        assert_eq!(step(Some(2), 1, 3), Some(0));
        assert_eq!(step(Some(0), -1, 3), Some(2));
        assert_eq!(step(None, 1, 0), None);
    }
}
