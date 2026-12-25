//! Вкладка стикеров в панели эмодзи: недавние и установленные наборы.
//! Наборы и картинки запрашиваются, только когда их показывают.

use crate::lang::tr;
use std::{cell::RefCell, collections::{HashMap, HashSet}, path::PathBuf, rc::Rc};

use gpui_kit::{prelude::FluentBuilder as _, *};
use tokio::sync::mpsc::UnboundedSender;

use crate::{
    model::{Cmd, Sticker},
    theme::{self, c},
};

const COLS: usize = 5;
/// Ячейка; в узкой колонке ряд сжимается.
const CELL: f32 = 62.;

#[derive(Default)]
pub(super) struct Stickers {
    pub recent: Vec<Sticker>,
    /// Номер и название набора.
    pub sets: Vec<(i64, String)>,
    pub loaded: HashMap<i64, Vec<Sticker>>,
    pub thumbs: HashMap<i64, PathBuf>,
    /// Открытый набор; `None` — недавние.
    chosen: Option<i64>,
    listed: bool,
    asked_sets: HashSet<i64>,
    asked_thumbs: HashSet<i64>,
}

impl Stickers {
    /// Вкладку открыли заново: списки обновляются, а несостоявшееся запрашивается ещё раз.
    pub fn reopen(&mut self) {
        self.listed = false;
        self.asked_sets.clear();
        self.asked_thumbs.clear();
    }
}

type OnSend = Rc<dyn Fn(i64, &mut App)>;
type Redraw = Rc<dyn Fn(&mut App)>;

pub(super) fn view(
    state: &Rc<RefCell<Stickers>>,
    cmds: &UnboundedSender<Cmd>,
    on_send: OnSend,
    redraw: Redraw,
) -> AnyElement {
    let (chosen, sets, count) = {
        let st = &mut *state.borrow_mut();
        if !st.listed {
            st.listed = true;
            let _ = cmds.send(Cmd::Stickers);
        }
        if let Some(set) = st.chosen {
            if !st.loaded.contains_key(&set) && st.asked_sets.insert(set) {
                let _ = cmds.send(Cmd::StickerSet { set });
            }
        }
        let shown = match st.chosen {
            Some(set) => st.loaded.get(&set).map_or(0, Vec::len),
            None => st.recent.len(),
        };
        (st.chosen, st.sets.clone(), shown)
    };
    let chip = |id: usize, set: Option<i64>, title: String| {
        let (state, redraw) = (state.clone(), redraw.clone());
        div()
            .id(("sticker-set", id))
            .flex_none()
            .px_2()
            .py_1()
            .rounded(px(8.))
            .text_sm()
            .cursor_pointer()
            .hover(|s| s.bg(c(theme::DIALOG_ACTIVE)))
            .when(set == chosen, |d| d.bg(c(theme::DIALOG_ACTIVE)))
            .child(title)
            .on_click(move |_, _, cx| {
                state.borrow_mut().chosen = set;
                redraw(cx);
            })
    };
    let chips = std::iter::once(chip(0, None, tr("Недавние", "Recent").into()))
        .chain(sets.iter().enumerate().map(|(i, (set, title))| chip(i + 1, Some(*set), title.chars().take(24).collect())));
    let body = if count == 0 {
        let empty = if chosen.is_none() { tr("Недавних пока нет", "No recent ones yet") } else { tr("Загрузка…", "Loading…") };
        div().flex_1().flex().items_center().justify_center().text_sm().opacity(0.6).child(empty).into_any_element()
    } else {
        let (state, cmds) = (state.clone(), cmds.clone());
        // Рисуются только видимые ряды, поэтому и картинки качаются только для них.
        uniform_list(("sticker-grid", chosen.unwrap_or(0) as u64), count.div_ceil(COLS), move |rows, _, _| {
            let st = &mut *state.borrow_mut();
            let shown = match chosen {
                Some(set) => st.loaded.get(&set).map(Vec::as_slice).unwrap_or_default(),
                None => &st.recent,
            };
            let mut missing = Vec::new();
            let out = rows
                .map(|row| {
                    let cells = shown.iter().enumerate().skip(row * COLS).take(COLS).map(|(i, sticker)| {
                        let id = sticker.id;
                        let picture = match st.thumbs.get(&id) {
                            Some(path) => img(crate::photo::file(path.clone())).w(relative(0.9)).h(px(CELL - 6.)).object_fit(ObjectFit::Contain).into_any_element(),
                            None => {
                                if st.asked_thumbs.insert(id) {
                                    missing.push(id);
                                }
                                div().text_2xl().child(sticker.emoji.clone()).into_any_element()
                            }
                        };
                        let on_send = on_send.clone();
                        div()
                            .id(("sticker", i))
                            .w(relative(0.2))
                            .h(px(CELL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.))
                            .cursor_pointer()
                            .hover(|s| s.bg(c(theme::DIALOG_ACTIVE)))
                            .child(picture)
                            .on_click(move |_, _, cx| on_send(id, cx))
                    });
                    div().flex().h(px(CELL)).children(cells.collect::<Vec<_>>())
                })
                .collect::<Vec<_>>();
            if !missing.is_empty() {
                let _ = cmds.send(Cmd::StickerThumbs { ids: missing });
            }
            out
        })
        .flex_1()
        .min_h_0()
        .into_any_element()
    };
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().id("sticker-sets").flex().gap_1().overflow_x_scroll().children(chips))
        .child(body)
        .into_any_element()
}
