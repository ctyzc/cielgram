//! Порядок закреплённых чатов меняют перетаскиванием, как в Telegram Desktop.

use super::*;

/// Что тащат: закреплённый чат и вкладка, где его взяли.
#[derive(Clone)]
pub(super) struct Dragged {
    pub id: i64,
    pub tab: usize,
    pub name: SharedString,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().px_3().py_2().rounded(px(theme::R_BOX)).bg(c(theme::COMPOSE)).border_1().border_color(c(theme::BORDER)).text_color(c(theme::FG)).text_sm().child(self.name.clone())
    }
}

impl Cielgram {
    pub(super) fn drop_pin(&mut self, from: &Dragged, onto: i64, cx: &mut Context<Self>) {
        // Пока тащили, могли перейти на другую вкладку.
        if from.tab != self.folder {
            return;
        }
        let archived = self.folder == ARCHIVE;
        let own = self.folder.checked_sub(1).and_then(|i| self.folders.get_mut(i));
        let (folder, order) = match own {
            Some(f) => {
                let Some(order) = crate::model::move_pin(&f.pinned, from.id, onto) else { return };
                f.pinned.clone_from(&order);
                (Some(f.id), order)
            }
            None => {
                let now: Vec<i64> = self.chats.iter().filter(|ch| ch.pinned && ch.archived == archived).map(|ch| ch.id).collect();
                let Some(order) = crate::model::move_pin(&now, from.id, onto) else { return };
                crate::model::pin_order(&mut self.chats, &order, archived);
                (None, order)
            }
        };
        let _ = self.tg.cmds.send(Cmd::ReorderPins { folder, archived, order });
        cx.notify();
    }
}
