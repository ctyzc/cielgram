//! Анимированные стикеры в ленте: TGS (Lottie в gzip) и WebM (VP9 с прозрачностью).
//!
//! У каждого стикера на экране свой поток, который готовит кадры заранее на два вперёд.
//! Окно забирает кадр, только когда стикер действительно нарисован: ушёл из виду —
//! поток встаёт на полной очереди и процессор не тратит, а через `KEEP` удаляется совсем.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use gpui_kit::*;

use crate::{
    sticker_check::{self as check, MAX_FILE, MAX_FRAMES, MAX_JSON},
    sticker_lottie::Lottie,
    vp9::{Decoder, Picture, Runtime},
};

/// Сторона кадра стикера в пикселях: вдвое больше, чем он занимает в пузыре.
const SIDE: u32 = 320;
/// Столько держим поток и последний кадр после того, как стикер пропал из виду.
const KEEP: Duration = Duration::from_secs(10);
/// Как часто проверяем, не появился ли стикер, когда двигать нечего.
const IDLE: Duration = Duration::from_millis(150);
/// Один кадр, который готовится дольше, — повод бросить стикер.
const SLOW: Duration = Duration::from_millis(500);
/// Видимый стикер без нового кадра дольше этого считается зависшим.
const STUCK: Duration = Duration::from_secs(5);
/// Больше потоков разом не запускаем: зависший остановить нельзя, но и копиться они не должны.
const MAX_WORKERS: usize = 24;
static WORKERS: AtomicUsize = AtomicUsize::new(0);

struct Frame {
    w: u32,
    h: u32,
    /// BGRA без умножения на прозрачность — так картинки ждёт GPUI.
    data: Vec<u8>,
    /// Сколько этот кадр держится на экране.
    len: Duration,
}

struct Entry {
    frames: mpsc::Receiver<Frame>,
    image: Option<Arc<RenderImage>>,
    due: Instant,
    /// Когда пришёл последний кадр или стикер снова стал виден.
    fresh: Instant,
    seen: Instant,
    /// Нарисован с прошлой смены кадров.
    visible: bool,
}

#[derive(Default)]
pub struct Stickers(RefCell<State>);

#[derive(Default)]
struct State {
    /// Сторона кадра; 0 — обычная для стикеров.
    side: u32,
    all: HashMap<PathBuf, Entry>,
    /// Не разобрались, зависли или не прошли проверку: второй раз не пробуем.
    bad: HashSet<PathBuf>,
    /// Статичные, прошедшие проверку.
    good: HashSet<PathBuf>,
}

impl Stickers {
    /// Проигрыватель с кадрами поменьше: для эмодзи в тексте.
    pub fn with_side(side: u32) -> Self {
        Self(RefCell::new(State { side, ..State::default() }))
    }

    fn side(state: &State) -> u32 {
        if state.side == 0 { SIDE } else { state.side }
    }

    /// Можно ли отдать статичный стикер окну на разбор.
    pub fn still(&self, path: &Path) -> bool {
        let state = &mut *self.0.borrow_mut();
        if state.good.contains(path) {
            return true;
        }
        if state.bad.contains(path) {
            return false;
        }
        let ok = read(path).and_then(|file| check::webp(&file)).is_ok();
        if ok { &mut state.good } else { &mut state.bad }.insert(path.to_path_buf());
        ok
    }

    /// Текущий кадр стикера из файла `path`; вызывается при отрисовке.
    /// `None`, пока кадра нет или файл не получилось разобрать.
    pub fn show(&self, path: &Path) -> Option<Arc<RenderImage>> {
        let state = &mut *self.0.borrow_mut();
        if state.bad.contains(path) {
            return None;
        }
        let now = Instant::now();
        if !state.all.contains_key(path) {
            // Свободного потока нет: попробуем при следующей отрисовке.
            let frames = spawn(path.to_path_buf(), Self::side(state))?;
            let entry = Entry { frames, image: None, due: now, fresh: now, seen: now, visible: true };
            state.all.insert(path.to_path_buf(), entry);
        }
        let e = state.all.get_mut(path)?;
        // Пока стикер не был виден, кадров от него и не ждали.
        if now.duration_since(e.seen) > Duration::from_secs(1) {
            e.fresh = now;
        }
        e.seen = now;
        e.visible = true;
        e.image.clone()
    }

    /// Двигает видимые стикеры. Возвращает: кадры, которые пора выгрузить из памяти окна;
    /// надо ли перерисовать окно; когда позвать снова.
    pub fn tick(&self) -> (Vec<Arc<RenderImage>>, bool, Duration) {
        let State { all, bad, .. } = &mut *self.0.borrow_mut();
        let now = Instant::now();
        let (mut old, mut changed, mut wait) = (Vec::new(), false, IDLE);
        all.retain(|path, e| {
            let mut keep = now.duration_since(e.seen) < KEEP;
            if keep && e.visible && now >= e.due {
                match e.frames.try_recv() {
                    Ok(f) => {
                        // Сильно отставший стикер не догоняет пропущенное, а идёт дальше с этого места.
                        e.due = if now.duration_since(e.due) > f.len { now + f.len } else { e.due + f.len };
                        e.fresh = now;
                        wait = wait.min(f.len);
                        if let Some(image) = render_image(f) {
                            old.extend(e.image.replace(image));
                            changed = true;
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) if now.duration_since(e.fresh) < STUCK => {
                        wait = wait.min(Duration::from_millis(10));
                    }
                    // Поток кончается только на ошибке. Ошибка или зависание: остаётся эмодзи.
                    Err(_) => {
                        bad.insert(path.clone());
                        keep = false;
                        changed = true;
                    }
                }
            } else if keep && e.visible {
                wait = wait.min(e.due - now);
            }
            if !keep {
                old.extend(e.image.take());
            }
            keep
        });
        if changed {
            // Перерисовка заново отметит те, что всё ещё на экране.
            all.values_mut().for_each(|e| e.visible = false);
        }
        (old, changed, wait.max(Duration::from_millis(5)))
    }
}

/// Файл стикера, но не больше `MAX_FILE`.
fn read(path: &Path) -> anyhow::Result<Vec<u8>> {
    let mut file = Vec::new();
    crate::vault::open(path)?.take(MAX_FILE as u64 + 1).read_to_end(&mut file)?;
    anyhow::ensure!(file.len() <= MAX_FILE, "слишком большой файл");
    Ok(file)
}

fn render_image(f: Frame) -> Option<Arc<RenderImage>> {
    let buffer = image::RgbaImage::from_raw(f.w, f.h, f.data)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

/// Место среди потоков; освобождается, когда поток кончается.
struct Slot;

impl Drop for Slot {
    fn drop(&mut self) {
        WORKERS.fetch_sub(1, Ordering::Relaxed);
    }
}

fn spawn(path: PathBuf, side: u32) -> Option<mpsc::Receiver<Frame>> {
    if WORKERS.fetch_add(1, Ordering::Relaxed) >= MAX_WORKERS {
        WORKERS.fetch_sub(1, Ordering::Relaxed);
        return None;
    }
    let slot = Slot;
    let (tx, rx) = mpsc::sync_channel(2);
    std::thread::Builder::new()
        .name("sticker".into())
        .stack_size(4 << 20)
        .spawn(move || {
            let _slot = slot;
            // Файл прислал собеседник: ошибка и паника оставляют эмодзи и ничего не роняют.
            let _ = std::panic::catch_unwind(|| play(&path, side, &tx));
        })
        .ok()?;
    Some(rx)
}

/// Крутит стикер по кругу, пока кадры кому-то нужны.
fn play(path: &Path, side: u32, tx: &mpsc::SyncSender<Frame>) -> anyhow::Result<()> {
    match path.extension().and_then(|e| e.to_str()) {
        Some("tgs") => tgs(&read(path)?, side, |f| tx.send(f).is_ok()),
        Some("webm") => webm(&read(path)?, side, |f| tx.send(f).is_ok()),
        _ => Ok(()),
    }
}

/// TGS: кадры рисуются по одному, не чаще тридцати в секунду.
fn tgs(file: &[u8], side: u32, mut send: impl FnMut(Frame) -> bool) -> anyhow::Result<()> {
    let mut json = String::new();
    flate2::read::GzDecoder::new(file).take(MAX_JSON as u64 + 1).read_to_string(&mut json)?;
    anyhow::ensure!(json.len() <= MAX_JSON, "слишком большой файл");
    let mut lottie = Lottie::new(check::lottie(&json)?, side as u16)?;
    let (from, to, rate) = lottie.frames();
    let (w, h) = lottie.size();
    let step = (rate / 30.0).round().max(1.0);
    let len = Duration::from_secs_f64(step / rate);
    loop {
        let mut at = from;
        while at < to {
            let started = Instant::now();
            let mut data = lottie.render(at, slow())?;
            anyhow::ensure!(started.elapsed() < slow(), "кадр рисуется слишком долго");
            for px in data.chunks_exact_mut(4) {
                let alpha = px[3] as u32;
                if alpha != 0 && alpha != 255 {
                    for c in &mut px[..3] {
                        *c = (*c as u32 * 255 / alpha).min(255) as u8;
                    }
                }
                px.swap(0, 2);
            }
            if !send(Frame { w, h, data, len }) {
                return Ok(());
            }
            at += step;
        }
    }
}

/// Один кадр из WebM: цвет и, если есть, отдельный поток с прозрачностью.
struct Packet<'a> {
    ms: u64,
    color: &'a [u8],
    alpha: Option<&'a [u8]>,
}

fn webm(file: &[u8], side: u32, mut send: impl FnMut(Frame) -> bool) -> anyhow::Result<()> {
    let packets = demux(file);
    anyhow::ensure!(!packets.is_empty() && packets.len() <= MAX_FRAMES, "число кадров");
    // Размер задаёт первый, ключевой кадр; у настоящих стикеров он дальше не меняется.
    let (w, h) = check::vp9(packets[0].color)?;
    anyhow::ensure!(w > 0 && h > 0, "нет ключевого кадра");
    // Объявлен раньше декодеров, чтобы закрыться после них.
    let _runtime = Runtime::start()?;
    // Сколько держать кадр из блока `i`.
    let len = |i: usize| match (packets.get(i), packets.get(i + 1)) {
        (Some(a), Some(b)) => Duration::from_millis(b.ms.saturating_sub(a.ms).clamp(10, 1000)),
        _ => Duration::from_millis(33),
    };
    loop {
        let mut color = Decoder::new(w, h)?;
        let mut alpha = match packets[0].alpha {
            Some(_) => Some(Decoder::new(w, h)?),
            None => None,
        };
        let (mut pictures, mut masks) = (Vec::new(), Vec::new());
        let mut shown = false;
        // Лишний проход в конце забирает то, что декодеры ещё держат.
        for i in 0..=packets.len() {
            let (started, waited) = (Instant::now(), crate::vp9::waited());
            match packets.get(i) {
                Some(p) => {
                    for data in [Some(p.color), p.alpha].into_iter().flatten() {
                        let size = check::vp9(data)?;
                        anyhow::ensure!(size == (0, 0) || size == (w, h), "кадр другого размера");
                    }
                    color.push(p.color, i as i64, &mut pictures)?;
                    if let (Some(alpha), Some(data)) = (&mut alpha, p.alpha) {
                        alpha.push(data, i as i64, &mut masks)?;
                    }
                }
                None => {
                    color.finish(&mut pictures)?;
                    if let Some(alpha) = &mut alpha {
                        alpha.finish(&mut masks)?;
                    }
                }
            }
            for picture in pictures.drain(..) {
                let at = picture.at;
                let mask = masks.iter().position(|m: &Picture| m.at == at).map(|i| masks.swap_remove(i));
                // Без своей маски кадр с прозрачностью стал бы непрозрачным квадратом.
                anyhow::ensure!(mask.is_some() || alpha.is_none(), "нет прозрачности");
                let frame = compose(&picture, mask.as_ref(), side, len(at as usize))?;
                // Ожидание соседних стикеров в очереди к декодеру в счёт не идёт.
                let own = started.elapsed().saturating_sub(crate::vp9::waited() - waited);
                anyhow::ensure!(own < slow(), "кадр декодируется слишком долго");
                shown = true;
                if !send(frame) {
                    return Ok(());
                }
            }
        }
        anyhow::ensure!(shown, "не декодируется");
    }
}

/// YUV 4:2:0 (BT.601) и прозрачность в BGRA, заодно уменьшая до `side`.
fn compose(f: &Picture, mask: Option<&Picture>, side: u32, len: Duration) -> anyhow::Result<Frame> {
    let (fw, fh) = (f.width, f.height);
    let k = (side as f32 / fw.max(fh) as f32).min(1.0);
    let w = ((fw as f32 * k).round() as usize).max(1);
    let h = ((fh as f32 * k).round() as usize).max(1);
    let mask = mask.filter(|m| m.width == fw && m.height == fh);
    let mut data = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            // Среднее по четырём точкам исходника: без него края при уменьшении рябят.
            let (mut luma, mut a) = (0u32, 0u32);
            for (dx, dy) in [(1, 1), (3, 1), (1, 3), (3, 3)] {
                let sx = (x * 4 + dx) * fw / (w * 4);
                let sy = (y * 4 + dy) * fh / (h * 4);
                luma += f.y[sy * fw + sx] as u32;
                a += mask.map_or(255, |m| m.y[sy * fw + sx] as u32);
            }
            let chroma = (y * fh / h / 2) * fw.div_ceil(2) + x * fw / w / 2;
            let l = ((luma / 4) as i32 - 16) * 298;
            let u = f.u[chroma] as i32 - 128;
            let v = f.v[chroma] as i32 - 128;
            let byte = |c: i32| ((l + c + 128) >> 8).clamp(0, 255) as u8;
            // Прозрачность хранится в яркости и тоже может идти в «телевизионном» диапазоне 16–235.
            let a = (((a / 4) as i32 - 16) * 298 + 128) >> 8;
            let a = if mask.is_some() { a.clamp(0, 255) as u8 } else { 255 };
            data.extend_from_slice(&[byte(516 * u), byte(-100 * u - 208 * v), byte(409 * v), a]);
        }
    }
    Ok(Frame { w: w as u32, h: h as u32, data, len })
}

/// Число переменной длины из EBML: значение и занятые байты.
/// `marker` — оставить старший бит, как в идентификаторах элементов.
fn vint(d: &[u8], marker: bool) -> Option<(u64, usize)> {
    let first = *d.first()?;
    let n = first.leading_zeros() as usize + 1;
    if n > 8 || d.len() < n {
        return None;
    }
    let mut v = if marker { first as u64 } else { first as u64 & (0xff >> n) };
    for b in &d[1..n] {
        v = v << 8 | *b as u64;
    }
    Some((v, n))
}

/// Следующий элемент: идентификатор и содержимое; `d` сдвигается за него.
fn element<'a>(d: &mut &'a [u8]) -> Option<(u64, &'a [u8])> {
    let (id, a) = vint(d, true)?;
    let (size, b) = vint(&d[a..], false)?;
    let rest = &d[a + b..];
    // Все единицы — «размер неизвестен»: элемент тянется до конца.
    let size = if size == (1 << (7 * b)) - 1 { rest.len() } else { usize::try_from(size).ok()?.min(rest.len()) };
    let body = &rest[..size];
    *d = &rest[size..];
    Some((id, body))
}

const SEGMENT: u64 = 0x1853_8067;
const CLUSTER: u64 = 0x1F43_B675;
const CLUSTER_TIME: u64 = 0xE7;
const SIMPLE_BLOCK: u64 = 0xA3;
const BLOCK_GROUP: u64 = 0xA0;
const BLOCK: u64 = 0xA1;
const ADDITIONS: u64 = 0x75A1;
const BLOCK_MORE: u64 = 0xA6;
const ADDITIONAL: u64 = 0xA5;

/// Достаёт кадры из WebM. Стикер — это одна видеодорожка без звука,
/// а время в нём, как почти всегда в WebM, в миллисекундах.
fn demux(file: &[u8]) -> Vec<Packet<'_>> {
    let mut out = Vec::new();
    let mut top = file;
    while let Some((id, mut segment)) = element(&mut top) {
        if id != SEGMENT {
            continue;
        }
        while let Some((id, mut cluster)) = element(&mut segment) {
            if id != CLUSTER {
                continue;
            }
            let mut base = 0u64;
            while let Some((id, body)) = element(&mut cluster) {
                match id {
                    CLUSTER_TIME => base = body.iter().take(8).fold(0, |v, b| v << 8 | *b as u64),
                    SIMPLE_BLOCK => out.extend(packet(body, base, None)),
                    BLOCK_GROUP => {
                        let (mut block, mut alpha, mut group) = (None, None, body);
                        while let Some((id, body)) = element(&mut group) {
                            match id {
                                BLOCK => block = Some(body),
                                ADDITIONS => {
                                    let mut more = body;
                                    while let Some((id, mut one)) = element(&mut more) {
                                        while let Some((inner, data)) = element(&mut one) {
                                            if id == BLOCK_MORE && inner == ADDITIONAL {
                                                alpha = Some(data);
                                            }
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        out.extend(block.and_then(|b| packet(b, base, alpha)));
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

fn packet<'a>(block: &'a [u8], base: u64, alpha: Option<&'a [u8]>) -> Option<Packet<'a>> {
    let (_track, n) = vint(block, false)?;
    let head = block.get(n..n + 3)?;
    let ms = base.saturating_add_signed(i16::from_be_bytes([head[0], head[1]]) as i64);
    // Склеенные в один блок кадры (lacing) у видео не используются.
    (head[2] & 0x06 == 0).then(|| Packet { ms, color: &block[n + 3..], alpha })
}

/// Стикеры демо-режима, вшитые в программу: номер сообщения и файл.
pub fn demo() -> Vec<(i32, PathBuf)> {
    let files: [(i32, &str, &[u8]); 3] = [
        (27, "webp", include_bytes!("../assets/demo-sticker.webp")),
        (28, "tgs", include_bytes!("../assets/demo-sticker.tgs")),
        (29, "webm", include_bytes!("../assets/demo-sticker.webm")),
    ];
    files
        .into_iter()
        .filter_map(|(id, ext, bytes)| {
            let path = std::env::temp_dir().join(format!("ciel-demo-sticker.{ext}"));
            std::fs::write(&path, bytes).ok()?;
            Some((id, path))
        })
        .collect()
}

/// Сколько может готовиться один кадр. Тесты, которые проверяют не это, просят не торопить:
/// на занятой машине исправный стикер не укладывается в срок.
fn slow() -> Duration {
    #[cfg(test)]
    if let Some(limit) = TEST_SLOW.get() {
        return limit;
    }
    SLOW
}

#[cfg(test)]
thread_local!(static TEST_SLOW: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) });

#[cfg(test)]
mod tests {
    // Не `*`: вместе с ним пришёл бы макрос `test` из gpui.
    use super::{Frame, Stickers, TEST_SLOW, demux, tgs, webm};

    fn patient() {
        TEST_SLOW.set(Some(std::time::Duration::from_secs(120)));
    }

    fn take(run: impl FnOnce(&mut dyn FnMut(Frame) -> bool) -> anyhow::Result<()>, n: usize) -> Vec<Frame> {
        let mut got = Vec::new();
        run(&mut |f| {
            got.push(f);
            got.len() < n
        })
        .unwrap();
        got
    }

    fn alpha(f: &Frame, x: u32, y: u32) -> u8 {
        f.data[((y * f.w + x) * 4 + 3) as usize]
    }

    #[test]
    fn tgs_moves_and_is_transparent() {
        patient();
        let file = include_bytes!("../assets/demo-sticker.tgs");
        let got = take(|send| tgs(file, 320, send), 20);
        assert_eq!((got[0].w, got[0].h), (320, 320));
        assert_eq!(alpha(&got[0], 2, 2), 0);
        assert!(got[0].data != got[15].data);
    }

    /// Один кадр самодельной анимации 512×512 из слоя с фигурами `shapes`; сторона кадра — 320.
    fn drawn(shapes: &str, layer: &str) -> anyhow::Result<Frame> {
        use std::io::Write;
        let json = format!(
            r#"{{"fr":60,"ip":0,"op":60,"w":512,"h":512,"layers":[{{"ty":4,"ip":0,"op":60,"ks":{{}}{layer},"shapes":[{shapes}]}}]}}"#
        );
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), Default::default());
        gz.write_all(json.as_bytes())?;
        let mut got = None;
        tgs(&gz.finish()?, 320, |f| {
            got = Some(f);
            false
        })?;
        got.ok_or_else(|| anyhow::anyhow!("нет кадра"))
    }

    const WHITE: &str = r#"{"ty":"fl","c":{"a":0,"k":[1,1,1,1]}}"#;
    /// Квадрат 400×400 посередине, обычным контуром.
    const SQUARE: &str = r#"{"ty":"sh","ks":{"a":0,"k":{"c":true,"v":[[56,56],[456,56],[456,456],[56,456]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]]}}}"#;

    #[test]
    fn rounded_corners_are_drawn() {
        patient();
        let corner = |f: &Frame| (alpha(f, 38, 38), alpha(f, 160, 38), alpha(f, 160, 160));
        assert_eq!(corner(&drawn(&format!("{SQUARE},{WHITE}"), "").unwrap()), (255, 255, 255));
        for radius in [
            r#"{"a":0,"k":100}"#,
            r#"{"a":1,"k":[{"t":0,"s":[100],"i":{"x":[1],"y":[1]},"o":{"x":[0],"y":[0]}},{"t":60,"s":[0]}]}"#,
        ] {
            let rd = format!(r#"{{"ty":"rd","r":{radius}}}"#);
            assert_eq!(corner(&drawn(&format!("{SQUARE},{rd},{WHITE}"), "").unwrap()), (0, 255, 255));
            // Скругление снаружи группы и прямоугольник вместо контура.
            let group = format!(r#"{{"ty":"gr","it":[{SQUARE},{WHITE},{{"ty":"tr"}}]}},{rd}"#);
            assert_eq!(corner(&drawn(&group, "").unwrap()), (0, 255, 255));
            let rect = r#"{"ty":"rc","p":{"a":0,"k":[256,256]},"s":{"a":0,"k":[400,400]}}"#;
            assert_eq!(corner(&drawn(&format!("{rect},{rd},{WHITE}"), "").unwrap()), (0, 255, 255));
        }
    }

    #[test]
    fn inner_contour_is_a_hole() {
        patient();
        let inner = r#"{"ty":"sh","ks":{"a":0,"k":{"c":true,"v":[[156,156],[156,356],[356,356],[356,156]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]]}}}"#;
        let f = drawn(&format!("{SQUARE},{inner},{WHITE}"), "").unwrap();
        assert_eq!((alpha(&f, 160, 160), alpha(&f, 60, 160)), (0, 255));
    }

    /// Много скруглений, огромные координаты и толщина, глубокая вложенность: отказ, а не зависание.
    #[test]
    fn costly_shapes_are_refused_quickly() {
        let started = std::time::Instant::now();
        // Нулевой радиус посреди анимации оставляет углы острыми, и каждое скругление удваивает их.
        let many = [r#"{"ty":"rd","r":{"a":1,"k":[{"t":0,"s":[0]}]}}"#; 60].join(",");
        assert!(drawn(&format!("{},{many},{WHITE}", [SQUARE; 50].join(",")), "").is_err());
        let huge = SQUARE.replace("456", "4e30");
        assert!(drawn(&format!("{huge},{WHITE}"), "").is_err());
        let thick = r#"{"ty":"st","c":{"a":0,"k":[1,1,1,1]},"w":{"a":0,"k":1e30}}"#;
        assert!(drawn(&format!("{SQUARE},{thick}"), "").is_err());
        let mut nested = format!("{SQUARE},{WHITE}");
        for _ in 0..50 {
            nested = format!(r#"{{"ty":"gr","it":[{nested}]}}"#);
        }
        let _ = drawn(&nested, "");
        let masks = r#"{"mode":"a","pt":{"a":0,"k":{"c":true,"v":[[0,0],[9,0],[9,9]],"i":[],"o":[]}}}"#;
        let masked = format!(r#","hasMask":true,"masksProperties":[{}]"#, [masks; 200].join(","));
        assert!(drawn(&format!("{SQUARE},{WHITE}"), &masked).is_err());
        assert!(started.elapsed() < std::time::Duration::from_secs(10), "{:?}", started.elapsed());
    }

    #[test]
    fn webm_keeps_alpha_and_loops() {
        patient();
        if !crate::vp9::has_vp9() {
            eprintln!("пропущено: в Windows нет декодера VP9");
            return;
        }
        let file = include_bytes!("../assets/demo-sticker.webm");
        let total = demux(file).len();
        assert!(total > 10 && demux(file).iter().all(|p| p.alpha.is_some()));
        let got = take(|send| webm(file, 320, send), total + 1);
        assert_eq!(got.len(), total + 1);
        assert_eq!(alpha(&got[0], 2, 2), 0);
        assert!(got[0].data.chunks_exact(4).any(|p| p[3] == 255));
        assert!(got[0].data == got[total].data);
    }

    /// Обрезанные и побитые копии настоящих файлов: любой ответ, кроме падения и зависания.
    #[test]
    fn damaged_copies_do_not_crash() {
        type Run = fn(&[u8]) -> anyhow::Result<()>;
        let cases: [(&[u8], Run); 2] = [
            (include_bytes!("../assets/demo-sticker.tgs"), |f| {
                let mut left = 3;
                tgs(f, 320, |_| { left -= 1; left > 0 })
            }),
            (include_bytes!("../assets/demo-sticker.webm"), |f| {
                let mut left = 40;
                webm(f, 320, |_| { left -= 1; left > 0 })
            }),
        ];
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        // Отдельно портим распакованный JSON: порча сжатого файла почти всегда ловится ещё gzip-ом.
        let mut json = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(cases[0].0), &mut json).unwrap();
        let text: Run = |json| {
            use std::io::Write;
            let mut gz = flate2::write::GzEncoder::new(Vec::new(), Default::default());
            gz.write_all(json)?;
            let mut left = 3;
            tgs(&gz.finish()?, 320, |_| { left -= 1; left > 0 })
        };
        for (file, run) in cases.into_iter().chain([(&json[..], text)]) {
            for round in 0..300 {
                let mut f = file.to_vec();
                if round % 3 == 0 {
                    f.truncate(next(f.len()));
                } else {
                    for _ in 0..=next(8) {
                        let at = next(f.len());
                        f[at] = next(256) as u8;
                    }
                }
                let _ = std::panic::catch_unwind(|| run(&f));
            }
        }
    }

    /// Испорченный стикер, который декодируется в соседнем потоке, не должен портить исправный.
    #[test]
    fn broken_neighbour_does_not_disturb() {
        if !crate::vp9::has_vp9() {
            eprintln!("пропущено: в Windows нет декодера VP9");
            return;
        }
        use std::sync::atomic::{AtomicBool, Ordering};
        let good: &[u8] = include_bytes!("../assets/demo-sticker.webm");
        let frames = |file: &[u8]| {
            let mut got = Vec::new();
            let _ = webm(file, 320, |f| {
                got.push(f.data);
                got.len() < 30
            });
            got
        };
        patient();
        let first = frames(good);
        assert_eq!(first.len(), 30);
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                patient();
                let mut at = 0;
                while !stop.load(Ordering::Relaxed) {
                    at = (at + 977) % good.len();
                    let mut file = good.to_vec();
                    file[at] ^= 0x5a;
                    frames(&file);
                }
            });
            let wrong = (0..40).filter(|_| frames(good) != first).count();
            stop.store(true, Ordering::Relaxed);
            assert_eq!(wrong, 0);
        });
    }

    /// Битый файл: эмодзи вместо стикера, и повторно он не разбирается.
    #[test]
    fn bad_file_falls_back_once() {
        let path = std::env::temp_dir().join(format!("ciel-test-bad-sticker-{}.tgs", std::process::id()));
        std::fs::write(&path, b"junk").unwrap();
        let stickers = Stickers::default();
        assert!(stickers.show(&path).is_none());
        let started = std::time::Instant::now();
        while !stickers.0.borrow().bad.contains(&path) && started.elapsed() < std::time::Duration::from_secs(60) {
            std::thread::sleep(std::time::Duration::from_millis(10));
            stickers.tick();
            // Как окно: пока стикер на экране, он заявляет о себе, иначе его забудут.
            stickers.show(&path);
        }
        assert!(stickers.0.borrow().bad.contains(&path));
        assert!(stickers.show(&path).is_none() && stickers.0.borrow().all.is_empty());
        assert!(!stickers.still(&path));
        std::fs::remove_file(path).unwrap();
    }

    /// Срок на кадр действует: то, что в него не укладывается, отбрасывается.
    #[test]
    fn a_frame_over_the_time_limit_is_refused() {
        TEST_SLOW.set(Some(std::time::Duration::ZERO));
        assert!(tgs(include_bytes!("../assets/demo-sticker.tgs"), 320, |_| false).is_err());
        if crate::vp9::has_vp9() {
            assert!(webm(include_bytes!("../assets/demo-sticker.webm"), 320, |_| false).is_err());
        }
    }

    #[test]
    fn broken_files_are_errors_not_panics() {
        assert!(tgs(b"not gzip", 320, |_| false).is_err());
        assert!(webm(b"\x1a\x45\xdf\xa3junk", 320, |_| false).is_err());
        assert!(demux(&[0x18, 0x53, 0x80, 0x67, 0xff, 0x1f, 0x43, 0xb6, 0x75, 0xff, 0xa3, 0x81]).is_empty());
    }
}
