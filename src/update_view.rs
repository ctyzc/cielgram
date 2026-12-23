//! Карточка обновления в правом нижнем углу. Ничего не ставит без нажатия.

use crate::lang::tr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui_kit::*;

use crate::theme::{self, c};
use crate::update::{self, Release};

enum State {
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Downloading(Release, Arc<AtomicU64>),
    Failed(String),
}

pub struct Updates {
    state: State,
}

impl Updates {
    /// Проверяет при запуске и раз в сутки, если это не выключено в настройках.
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            loop {
                let alive = this.update(cx, |this, cx| {
                    if crate::settings::check_updates() && update::automatic_allowed() {
                        this.check(false, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs(24 * 60 * 60)).await;
            }
        })
        .detach();
        Self { state: State::Idle }
    }

    /// `asked`: нажали кнопку, тогда показываем и «обновлений нет», и ошибки.
    pub fn check(&mut self, asked: bool, cx: &mut Context<Self>) {
        if matches!(self.state, State::Checking | State::Downloading(..)) {
            return;
        }
        if asked {
            self.state = State::Checking;
            cx.notify();
        }
        let work = cx.background_executor().spawn(async { update::check() });
        cx.spawn(async move |this, cx| {
            let found = work.await;
            this.update(cx, |this, cx| {
                if matches!(this.state, State::Downloading(..)) {
                    return;
                }
                match found {
                    Ok(Some(release)) => this.state = State::Available(release),
                    Ok(None) if asked => this.state = State::UpToDate,
                    Err(e) if asked => this.state = State::Failed(format!("{e:#}")),
                    _ => return,
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        let State::Available(release) = &self.state else { return };
        let release = release.clone();
        let Some(dir) = update::installed_dir() else {
            crate::desktop::open_url(cx, &release.page());
            return;
        };
        let done = Arc::new(AtomicU64::new(0));
        self.state = State::Downloading(release.clone(), done.clone());
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            let installer = update::download(&release, &done)?;
            update::run_installer(&installer, &dir)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| match result {
                Ok(()) => cx.quit(),
                Err(e) => {
                    this.state = State::Failed(format!("{e:#}"));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        // Пока качается, перерисовываем счётчик.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                let going = this.update(cx, |this, cx| {
                    cx.notify();
                    matches!(this.state, State::Downloading(..))
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.state = State::Idle;
        cx.notify();
    }
}

fn button(id: &'static str, label: &str, main: bool, cx: &mut Context<Updates>, on: fn(&mut Updates, &mut Context<Updates>)) -> impl IntoElement {
    div()
        .id(id)
        .px_3()
        .py_1()
        .rounded(px(theme::R_BUTTON))
        .text_sm()
        .cursor_pointer()
        .bg(c(if main { theme::on_colors().0 } else { theme::DIALOG_ACTIVE }))
        .text_color(c(if main { theme::on_colors().1 } else { theme::FG }))
        .on_click(cx.listener(move |this, _, _, cx| on(this, cx)))
        .child(label.to_string())
}

impl Render for Updates {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, hint) = match &self.state {
            State::Idle => return div().into_any_element(),
            State::Checking => (tr("Проверяю обновления…", "Checking for updates…").to_string(), String::new()),
            State::UpToDate => (tr("Обновлений нет", "No updates").to_string(), tf!("У вас версия {}", "You have version {}", update::CURRENT)),
            State::Available(r) => (
                tf!("Вышла версия {}", "Version {} is out", r.version),
                if update::installed_dir().is_some() {
                    tf!("У вас {}. Программа закроется, обновится и откроется снова.", "You have {}. The program will close, update and open again.", update::CURRENT)
                } else {
                    tf!("У вас {}. Эта копия запущена без установки, скачайте новую со страницы релиза.", "You have {}. This copy runs without installation, download the new one from the release page.", update::CURRENT)
                },
            ),
            State::Downloading(r, done) => (
                tf!("Скачиваю версию {}", "Downloading version {}", r.version),
                tf!("{:.1} МБ", "{:.1} MB", done.load(Ordering::Relaxed) as f64 / 1_048_576.),
            ),
            State::Failed(e) => (tr("Обновление не удалось", "Update failed").to_string(), e.clone()),
        };
        let buttons = match &self.state {
            State::Available(_) => {
                let label = if update::installed_dir().is_some() { tr("Обновить", "Update") } else { tr("Открыть страницу", "Open page") };
                vec![
                    button("update-go", label, true, cx, Self::install).into_any_element(),
                    button("update-later", tr("Позже", "Later"), false, cx, Self::close).into_any_element(),
                ]
            }
            State::UpToDate | State::Failed(_) => vec![button("update-close", tr("Закрыть", "Close"), false, cx, Self::close).into_any_element()],
            _ => Vec::new(),
        };
        deferred(
            div()
                .absolute()
                .right(px(16.))
                .bottom(px(16.))
                .w(px(320.))
                .p_4()
                .flex()
                .flex_col()
                .gap_2()
                .occlude()
                .rounded(px(theme::R_PANEL))
                .bg(c(theme::PANEL))
                .border_1()
                .border_color(c(0x2a2c33))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(div().text_color(c(theme::FG)).child(title))
                .child(div().text_xs().text_color(c(theme::SUB)).child(hint))
                .child(div().flex().gap_2().children(buttons)),
        )
        .with_priority(30)
        .into_any_element()
    }
}
