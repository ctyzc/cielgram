//! Проигрывание голосовых и аудио внутри окна: декодирование, состояние плеера и карточка в пузыре.
//! Одновременно играет только одно сообщение.

use crate::{
    lang::tr,
    model::{MediaKind, Msg},
    stretch::{Dial, Stretch},
};
use std::{io::BufReader, path::Path, time::Duration};

use gpui_kit::*;
use rodio::{DeviceSinkBuilder, MixerDeviceSink, Source, buffer::SamplesBuffer};

/// Чат и номер сообщения.
pub type Key = (i64, i32);

/// Готовый к проигрыванию звук.
pub type Clip = Box<dyn Source + Send>;

/// Снимок плеера для отрисовки.
#[derive(Clone, Copy, Debug)]
pub struct Playback {
    pub key: Key,
    pub pos: Duration,
    pub total: Duration,
    pub playing: bool,
}

#[derive(Default)]
pub struct Player {
    device: Option<MixerDeviceSink>,
    /// Что загружено: сообщение, плеер, длина и (у голосовых) скорость с местом в записи.
    current: Option<(Key, rodio::Player, Duration, Option<Dial>)>,
    /// Доигравшее само, ещё не обработанное окном.
    finished: Option<Key>,
    /// Что пользователь просил включить последним: файл ещё может скачиваться или декодироваться.
    wanted: Option<Key>,
}

impl Player {
    /// Пользователь просит включить это сообщение; играющее замолкает.
    pub fn request(&mut self, key: Key) {
        self.current = None;
        self.finished = None;
        self.wanted = Some(key);
    }

    pub fn is_wanted(&self, key: Key) -> bool {
        self.wanted == Some(key)
    }

    /// Пауза или продолжение. `false`, если это сообщение сейчас не загружено в плеер.
    pub fn toggle(&mut self, key: Key) -> bool {
        match &self.current {
            Some((k, p, ..)) if *k == key && !p.empty() => {
                if p.is_paused() {
                    p.play();
                } else {
                    p.pause();
                }
                true
            }
            _ => false,
        }
    }

    /// Включает декодированный звук, если пользователь за это время не выбрал другое сообщение.
    /// `fallback` — длительность из Telegram на случай, когда файл её не сообщает.
    /// `speed` есть только у голосовых: скорость в десятых долях, тон не меняется.
    pub fn start(&mut self, key: Key, clip: Clip, fallback: Duration, speed: Option<u8>) -> anyhow::Result<()> {
        if !self.is_wanted(key) {
            return Ok(());
        }
        self.wanted = None;
        if self.device.is_none() {
            let mut device = DeviceSinkBuilder::open_default_sink()?;
            device.log_on_drop(false);
            self.device = Some(device);
        }
        let Some(device) = &self.device else { return Ok(()) };
        let total = clip.total_duration().unwrap_or(fallback);
        let player = rodio::Player::connect_new(device.mixer());
        let dial = speed.map(Dial::new);
        match &dial {
            Some(dial) => player.append(Stretch::new(clip, dial.clone())),
            None => player.append(clip),
        }
        self.current = Some((key, player, total, dial));
        Ok(())
    }

    /// Перематывает загруженное сообщение на долю `part` от длины.
    pub fn seek(&mut self, key: Key, part: f32) {
        if let Some((_, p, total, _)) = self.current.as_ref().filter(|(k, ..)| *k == key) {
            // Не вышло (формат без перемотки): играем дальше с того же места.
            let _ = p.try_seek(total.mul_f32(part.clamp(0.0, 1.0)));
        }
    }

    /// Меняет скорость того голосового, что загружено сейчас.
    pub fn set_speed(&mut self, tenths: u8) {
        if let Some((.., Some(dial))) = &self.current {
            dial.set_speed(tenths);
        }
    }

    /// Что доиграло до конца само (не остановили и не сменили); отдаётся один раз.
    pub fn take_finished(&mut self) -> Option<Key> {
        self.finished.take()
    }

    /// Замолкает совсем (например, открыли видео).
    pub fn stop(&mut self) {
        self.current = None;
        self.wanted = None;
        self.finished = None;
    }

    /// Останавливает проигрывание этого сообщения (например, его удалили).
    pub fn forget(&mut self, key: Key) {
        if self.wanted == Some(key) {
            self.wanted = None;
        }
        if self.current.as_ref().is_some_and(|(k, ..)| *k == key) {
            self.current = None;
        }
    }

    /// Текущее состояние. Доигравшее убирается, и устройство вывода освобождается.
    pub fn snapshot(&mut self) -> Option<Playback> {
        if let Some((key, ..)) = self.current.as_ref().filter(|(_, p, ..)| p.empty()) {
            self.finished = Some(*key);
            self.current = None;
        }
        let Some((key, p, total, dial)) = &self.current else {
            if self.wanted.is_none() {
                self.device = None;
            }
            return None;
        };
        // Ускоренное: часы плеера идут по выходу, а полосе нужно место в самой записи.
        let pos = dial.as_ref().map_or_else(|| p.get_pos(), Dial::position);
        Some(Playback { key: *key, pos: pos.min(*total), total: *total, playing: !p.is_paused() })
    }
}

/// Следующее после `id` голосовое в ленте чата (она идёт от старых к новым).
pub fn next_voice(msgs: &[Msg], id: i32) -> Option<i32> {
    msgs.iter()
        .filter(|m| m.id > id && m.media.as_ref().is_some_and(|mi| mi.kind == MediaKind::Voice))
        .map(|m| m.id)
        .min()
}

/// Следующая скорость по кнопке: 1 → 1,5 → 2 → 1.
pub fn next_speed(tenths: u8) -> u8 {
    match tenths {
        10 => 15,
        15 => 20,
        _ => 10,
    }
}

fn speed_label(tenths: u8) -> &'static str {
    match tenths {
        15 => tr("1,5×", "1.5×"),
        20 => "2×",
        _ => "1×",
    }
}

/// Кнопка скорости: что показывать и что делать по нажатию.
pub type SpeedButton = (u8, Box<dyn Fn(&mut Window, &mut App)>);

/// Открывает файл: Ogg/Opus (голосовые Telegram) декодируем сами, остальное отдаём rodio.
/// Вызывать из фонового потока.
pub fn open(path: &Path) -> anyhow::Result<Clip> {
    let file = crate::vault::open(path)?;
    match opus_pure::OggOpusReader::new(BufReader::new(file)) {
        Ok(reader) => Ok(Box::new(decode_opus(reader)?)),
        Err(_) => {
            let file = crate::vault::open(path)?;
            let len = file.len();
            Ok(Box::new(rodio::Decoder::builder().with_data(BufReader::new(file)).with_byte_len(len).with_seekable(true).build()?))
        }
    }
}

fn decode_opus(mut reader: opus_pure::OggOpusReader<BufReader<crate::vault::Reader>>) -> anyhow::Result<SamplesBuffer> {
    const RATE: i32 = 48_000;
    let head = reader.head().clone();
    let channels = head.channel_count as usize;
    let (Some(count), Some(rate)) = (std::num::NonZero::new(channels as u16), std::num::NonZero::new(RATE as u32)) else {
        anyhow::bail!(tr("в файле нет звуковых каналов", "the file has no audio channels"));
    };
    let mut decoder = head.decoder(RATE)?;
    let mut trim = opus_pure::Trim::new(&head, RATE, channels)?;
    let mut block = vec![0.0f32; opus_pure::MAX_PACKET_SAMPLES * channels];
    let mut samples = Vec::new();
    for packet in reader.packets() {
        let packet = packet?;
        let n = decoder.decode(&packet.data, opus_pure::MAX_PACKET_SAMPLES, &mut block)?;
        samples.extend_from_slice(trim.keep(&packet, &block[..n * channels]));
    }
    Ok(SamplesBuffer::new(count, rate, samples))
}

/// Доля проигранного от 0 до 1.
fn progress(pos: Duration, total: Duration) -> f32 {
    if total.is_zero() { 0.0 } else { (pos.as_secs_f32() / total.as_secs_f32()).clamp(0.0, 1.0) }
}

/// Цвета карточки: чем рисуем (кнопка, волна, текст) и на чём она лежит.
#[derive(Clone, Copy)]
pub struct Colors {
    pub ink: u32,
    pub paper: u32,
}

/// Что показывает карточка, кроме состояния плеера.
pub struct Card {
    pub id: i32,
    /// Название над полосой; у голосового в переписке его нет.
    pub title: Option<String>,
    pub note: String,
    /// Волна голосового (по 5 бит на отсчёт); без неё — ровная полоса.
    pub wave: Option<Vec<u8>>,
    /// Точка «ещё не прослушано».
    pub unplayed: bool,
    pub colors: Colors,
}

/// Столбиков в волне.
const BARS: usize = 80;

/// Высоты столбиков от 0 до 1: отсчёты Telegram сведены к нужному числу по самому громкому.
fn bars(packed: &[u8]) -> Vec<f32> {
    let count = packed.len() * 8 / 5;
    let level = |i: usize| {
        let (byte, shift) = (i * 5 / 8, i * 5 % 8);
        let two = u16::from(packed[byte]) | (u16::from(packed.get(byte + 1).copied().unwrap_or(0)) << 8);
        ((two >> shift) & 31) as f32 / 31.0
    };
    (0..BARS)
        .map(|i| {
            if count == 0 {
                return 0.0;
            }
            let from = i * count / BARS;
            let to = ((i + 1) * count / BARS).max(from + 1).min(count);
            (from..to).map(level).fold(0.0, f32::max)
        })
        .collect()
}

/// Треугольник «играть»: рисуем сами, значок из набора только контурный, а эмодзи тут чужие.
fn play_mark(color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let at = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
            let mut path = PathBuilder::fill();
            path.move_to(at(3.0, 1.0));
            path.line_to(at(15.0, 8.0));
            path.line_to(at(3.0, 15.0));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .w(px(16.))
    .h(px(16.))
}

/// Карточка голосового или аудио: круглая кнопка, волна или полоса, время.
pub fn card(
    what: Card,
    state: Option<Playback>,
    click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    seek: impl Fn(f32, &mut Window, &mut App) + 'static,
    speed: Option<SpeedButton>,
) -> AnyElement {
    let Card { id, title, note, wave, unplayed, colors } = what;
    let ink = crate::theme::c(colors.ink);
    let paper = crate::theme::c(colors.paper);
    let dim = ink.opacity(0.3);
    let playing = state.is_some_and(|s| s.playing);
    let part = state.map_or(0.0, |s| progress(s.pos, s.total));
    let icon = if playing {
        let bar = || div().w(px(4.)).h(px(14.)).rounded(px(1.)).bg(paper);
        div().flex().gap(px(4.)).child(bar()).child(bar()).into_any_element()
    } else {
        play_mark(paper).into_any_element()
    };
    let line = match wave {
        Some(wave) => div().flex().items_center().gap(px(1.)).h_full().children(bars(&wave).into_iter().enumerate().map(|(i, level)| {
            let played = state.is_some() && (i as f32) < part * BARS as f32;
            div().w(px(2.)).h(px(2. + 18. * level)).flex_none().rounded(px(1.)).bg(if played { ink } else { dim })
        })),
        None => div().flex().items_center().h_full().child(
            div().w_full().h(px(4.)).rounded_full().bg(dim).child(div().h_full().rounded_full().bg(ink).w(relative(part))),
        ),
    };
    div()
        .id(("media", id as usize))
        .flex()
        .items_center()
        .gap_3()
        .py_1()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, click)
        .child(div().size(px(40.)).flex_none().flex().items_center().justify_center().rounded_full().bg(ink).child(icon))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .w(px(240.))
                .children(title.map(|t| div().truncate().font_weight(FontWeight::SEMIBOLD).child(t)))
                .child(div().relative().w_full().h(px(22.)).child(line).children(state.map(|_| seek_strip(seek))))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_xs()
                        .child(div().opacity(0.7).child(note))
                        .children(unplayed.then(|| div().size(px(8.)).rounded_full().bg(ink))),
                ),
        )
        // Только у того, что сейчас играет или на паузе.
        .children(speed.filter(|_| state.is_some()).map(|(tenths, press)| {
            div()
                .id(("speed", id as usize))
                .flex_none()
                .w(px(40.))
                .py(px(2.))
                .flex()
                .justify_center()
                .rounded_full()
                .bg(hsla(0., 0., 0.5, 0.2))
                .text_xs()
                .child(speed_label(tenths))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    // Иначе тот же клик дойдёт до карточки и поставит на паузу.
                    cx.stop_propagation();
                    press(window, cx);
                })
        }))
        .into_any_element()
}

/// Невидимые отрезки поверх полосы: клик по отрезку перематывает на него.
fn seek_strip(seek: impl Fn(f32, &mut Window, &mut App) + 'static) -> Div {
    const STEPS: usize = 50;
    let seek = std::rc::Rc::new(seek);
    div().absolute().inset_0().flex().children((0..STEPS).map(|i| {
        let seek = seek.clone();
        div().id(("seek", i)).flex_1().h_full().on_mouse_down(MouseButton::Left, move |_, window, cx| {
            // Иначе тот же клик дойдёт до карточки и поставит на паузу.
            cx.stop_propagation();
            seek(i as f32 / STEPS as f32, window, cx);
        })
    }))
}

#[cfg(test)]
mod tests {
    // Не `*`: вместе с ним пришёл бы макрос `test` из gpui.
    use super::{BARS, Duration, MediaKind, Msg, Source, bars, demo_tone, next_speed, next_voice, open, progress};

    /// Голосовые и музыка из кэша зашифрованы: играются без открытой копии.
    #[test]
    fn a_sealed_file_is_decoded() {
        if !crate::vp9::has_mp4() {
            return;
        }
        let path = std::env::temp_dir().join(format!("ciel-audio-sealed-{}.m4a", std::process::id()));
        let mut out = crate::vault::Writer::create(&path).unwrap();
        std::io::Write::write_all(&mut out, include_bytes!("../assets/demo.mp4")).unwrap();
        drop(out);
        assert!(super::open(&path).unwrap().next().is_some());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn speed_goes_round_and_the_next_voice_is_the_nearest_newer_one() {
        assert_eq!([10, 15, 20, 0].map(next_speed), [15, 20, 10, 10]);
        let msg = |id, kind| {
            let media = serde_json::json!({ "kind": kind, "label": "", "size": 0, "w": 0, "h": 0, "duration": 1, "animated": false });
            serde_json::from_value::<Msg>(serde_json::json!({
                "id": id, "chat_id": 1, "outgoing": false, "sender": "", "text": "", "date": 0, "reply_to": null,
                "edited": false, "spans": [], "reactions": [], "service": null, "media": media,
            }))
            .unwrap()
        };
        let list = [msg(1, MediaKind::Voice), msg(2, MediaKind::Audio), msg(3, MediaKind::Voice), msg(4, MediaKind::Voice)];
        assert_eq!(next_voice(&list, 1), Some(3));
        assert_eq!(next_voice(&list, 3), Some(4));
        assert_eq!(next_voice(&list, 4), None);
    }

    #[test]
    fn the_wave_is_read_as_telegram_packs_it() {
        // Два отсчёта по 5 бит: 31 и 0.
        let wave = bars(&[31, 0]);
        assert_eq!(wave.len(), BARS);
        assert_eq!((wave[0], wave[BARS - 1]), (1.0, 0.0));
        assert!(bars(&[]).iter().all(|&v| v == 0.0));
    }

    #[test]
    fn progress_is_clamped() {
        let s = Duration::from_secs;
        assert_eq!(progress(s(3), s(12)), 0.25);
        assert_eq!(progress(s(20), s(12)), 1.0);
        assert_eq!(progress(s(1), Duration::ZERO), 0.0);
    }

    #[test]
    fn decoded_voice_can_be_seeked() {
        let path = std::env::temp_dir().join(format!("ciel-audio-seek-{}.ogg", std::process::id()));
        std::fs::write(&path, demo_tone(2)).unwrap();
        let clip = open(&path);
        let _ = std::fs::remove_file(&path);
        clip.unwrap().try_seek(Duration::from_secs(1)).unwrap();
    }

    #[test]
    fn ogg_opus_decodes() {
        let path = std::env::temp_dir().join(format!("ciel-audio-test-{}.ogg", std::process::id()));
        std::fs::write(&path, demo_tone(1)).unwrap();
        let clip = open(&path);
        let _ = std::fs::remove_file(&path);
        let total = clip.unwrap().total_duration().unwrap();
        assert!((total.as_secs_f32() - 1.0).abs() < 0.05, "{total:?}");
    }
}

/// Тихий тон в Ogg/Opus, как голосовое из Telegram: для демо-режима и тестов.
pub fn demo_tone(seconds: u32) -> Vec<u8> {
    let make = || -> anyhow::Result<Vec<u8>> {
        let mut encoder = opus_pure::OpusEncoder::new(48_000, 1, opus_pure::Application::Voip)?;
        let head = opus_pure::OpusHead::for_encoder(&encoder, 48_000);
        let pre_skip = head.pre_skip as u32;
        let mut out = Vec::new();
        let mut writer = opus_pure::OggOpusWriter::new(&mut out, head)?;
        let mut packet = vec![0u8; opus_pure::MAX_PACKET_BYTES];
        let mut t = 0u32;
        // Кадры по 20 мс, с запасом на задержку кодера.
        for _ in 0..(seconds * 48_000 + pre_skip).div_ceil(960) {
            let pcm: Vec<f32> = (0..960)
                .map(|_| {
                    t += 1;
                    (t as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.1
                })
                .collect();
            let n = encoder.encode(&pcm, 960, &mut packet)?;
            writer.write_packet(&packet[..n])?;
        }
        writer.finish()?;
        Ok(out)
    };
    make().unwrap_or_default()

}
