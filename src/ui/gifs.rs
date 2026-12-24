//! GIF в ленте играют сами: без звука, по кругу и только пока на виду.
//!
//! У каждого играющего свой поток с декодером, который готовит два кадра вперёд. Ушёл из виду —
//! поток стоит на полной очереди, а через `KEEP` удаляется. Пока окно свёрнуто или спрятано,
//! кадры никто не забирает. Разом играют не больше `MAX_PLAYING`, остальные стоят миниатюрами.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use gpui_kit::*;

use crate::video::{self, GifFrame};

pub(super) type Key = (i64, i32);

const MAX_PLAYING: usize = 4;
const KEEP: Duration = Duration::from_secs(3);
const IDLE: Duration = Duration::from_millis(150);
/// Видимый GIF без нового кадра дольше этого считается зависшим.
const STUCK: Duration = Duration::from_secs(10);

struct Player {
    frames: mpsc::Receiver<GifFrame>,
    image: Option<Arc<RenderImage>>,
    due: Instant,
    fresh: Instant,
    seen: Instant,
    visible: bool,
}

#[derive(Default)]
struct State {
    /// Скачанные файлы.
    files: HashMap<Key, PathBuf>,
    players: HashMap<Key, Player>,
    /// Не декодируются: остаются миниатюрой.
    bad: HashSet<Key>,
}

#[derive(Default)]
pub(super) struct Gifs(RefCell<State>);

impl Gifs {
    /// Возвращает `true`, если файл новый.
    pub fn add(&self, key: Key, path: PathBuf) -> bool {
        self.0.borrow_mut().files.insert(key, path.clone()) != Some(path)
    }

    /// Текущий кадр; вызывается при отрисовке. `None`: показывать миниатюру.
    pub fn show(&self, key: Key) -> Option<Arc<RenderImage>> {
        let state = &mut *self.0.borrow_mut();
        if state.bad.contains(&key) {
            return None;
        }
        let now = Instant::now();
        if !state.players.contains_key(&key) {
            let path = state.files.get(&key)?;
            if state.players.len() >= MAX_PLAYING {
                return None;
            }
            let frames = video::gif_frames(path.clone())?;
            let player = Player { frames, image: None, due: now, fresh: now, seen: now, visible: true };
            state.players.insert(key, player);
        }
        let p = state.players.get_mut(&key)?;
        if now.duration_since(p.seen) > Duration::from_secs(1) {
            p.fresh = now;
        }
        p.seen = now;
        p.visible = true;
        p.image.clone()
    }

    /// Двигает видимые. `paused`: окна не видно или поверх открыт просмотр.
    /// Возвращает кадры на выгрузку, надо ли перерисовать окно и когда позвать снова.
    pub fn tick(&self, paused: bool) -> (Vec<Arc<RenderImage>>, bool, Duration) {
        let State { players, bad, .. } = &mut *self.0.borrow_mut();
        let now = Instant::now();
        let (mut old, mut changed, mut wait) = (Vec::new(), false, IDLE);
        if paused {
            // Никого не забываем: при возвращении играют дальше с того же места.
            players.values_mut().for_each(|p| (p.seen, p.fresh) = (now, now));
            return (old, changed, wait);
        }
        players.retain(|key, p| {
            let mut keep = now.duration_since(p.seen) < KEEP;
            if keep && p.visible && now >= p.due {
                match p.frames.try_recv() {
                    Ok(f) => {
                        p.due = if now.duration_since(p.due) > f.len { now + f.len } else { p.due + f.len };
                        p.fresh = now;
                        wait = wait.min(f.len);
                        if let Some(buffer) = image::RgbaImage::from_raw(f.w, f.h, f.data) {
                            old.extend(p.image.replace(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]))));
                            changed = true;
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) if now.duration_since(p.fresh) < STUCK => {
                        wait = wait.min(Duration::from_millis(10));
                    }
                    Err(_) => {
                        bad.insert(*key);
                        keep = false;
                        changed = true;
                    }
                }
            } else if keep && p.visible {
                wait = wait.min(p.due - now);
            }
            if !keep {
                old.extend(p.image.take());
                changed = true;
            }
            keep
        });
        if changed {
            players.values_mut().for_each(|p| p.visible = false);
        }
        (old, changed, wait.max(Duration::from_millis(5)))
    }
}

#[cfg(test)]
mod tests {
    // Не `*`: вместе с ним пришёл бы макрос `test` из gpui.
    use super::{Duration, Gifs, MAX_PLAYING};

    #[test]
    fn only_a_few_play_and_a_broken_file_stays_still() {
        let gifs = Gifs::default();
        let path = std::env::temp_dir().join(format!("ciel-test-bad-gif-{}.mp4", std::process::id()));
        std::fs::write(&path, b"junk").unwrap();
        for id in 0..MAX_PLAYING as i32 + 3 {
            gifs.add((1, id), path.clone());
            assert!(gifs.show((1, id)).is_none());
        }
        assert_eq!(gifs.0.borrow().players.len(), MAX_PLAYING);
        // Ждём, пока все четыре признают сломанными: на медленной машине декодер отвечает секунды.
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while gifs.0.borrow().bad.len() < MAX_PLAYING && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            gifs.tick(false);
            // Видимые заявляют о себе на каждом шаге, иначе через `KEEP` плеер забудут. Забытый
            // при долгой паузе этот же вызов заводит заново.
            for id in 0..MAX_PLAYING as i32 {
                gifs.show((1, id));
            }
        }
        assert_eq!(gifs.0.borrow().bad.len(), MAX_PLAYING);
        assert!(gifs.show((1, 0)).is_none() && gifs.0.borrow().players.is_empty());
        let _ = std::fs::remove_file(path);
    }
}
