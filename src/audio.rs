//! Проигрывание голосовых и аудио внутри окна: декодирование, состояние плеера и карточка в пузыре.
//! Одновременно играет только одно сообщение.

use crate::lang::tr;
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
    current: Option<(Key, rodio::Player, Duration)>,
    /// Что пользователь просил включить последним: файл ещё может скачиваться или декодироваться.
    wanted: Option<Key>,
}

impl Player {
    /// Пользователь просит включить это сообщение; играющее замолкает.
    pub fn request(&mut self, key: Key) {
        self.current = None;
        self.wanted = Some(key);
    }

    pub fn is_wanted(&self, key: Key) -> bool {
        self.wanted == Some(key)
    }

    /// Пауза или продолжение. `false`, если это сообщение сейчас не загружено в плеер.
    pub fn toggle(&mut self, key: Key) -> bool {
        match &self.current {
            Some((k, p, _)) if *k == key && !p.empty() => {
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
    pub fn start(&mut self, key: Key, clip: Clip, fallback: Duration) -> anyhow::Result<()> {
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
        player.append(clip);
        self.current = Some((key, player, total));
        Ok(())
    }

    /// Перематывает загруженное сообщение на долю `part` от длины.
    pub fn seek(&mut self, key: Key, part: f32) {
        if let Some((_, p, total)) = self.current.as_ref().filter(|(k, ..)| *k == key) {
            // Не вышло (формат без перемотки): играем дальше с того же места.
            let _ = p.try_seek(total.mul_f32(part.clamp(0.0, 1.0)));
        }
    }

    /// Замолкает совсем (например, открыли видео).
    pub fn stop(&mut self) {
        self.current = None;
        self.wanted = None;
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
        if self.current.as_ref().is_some_and(|(_, p, _)| p.empty()) {
            self.current = None;
        }
        let Some((key, p, total)) = &self.current else {
            if self.wanted.is_none() {
                self.device = None;
            }
            return None;
        };
        Some(Playback { key: *key, pos: p.get_pos().min(*total), total: *total, playing: !p.is_paused() })
    }
}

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

/// Карточка голосового или аудио: кнопка, название, полоса и время.
pub fn card(
    id: i32,
    title: String,
    note: String,
    state: Option<Playback>,
    click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    seek: impl Fn(f32, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let tint = hsla(0., 0., 0.5, 0.15);
    let playing = state.is_some_and(|s| s.playing);
    let part = state.map_or(0.0, |s| progress(s.pos, s.total));
    // Значок паузы рисуем сами: эмодзи «⏸» в Windows выглядит чужеродно.
    let icon = if playing {
        let bar = || div().w(px(4.)).h(px(14.)).rounded(px(1.)).bg(hsla(0., 0., 0.6, 1.0));
        div().flex().gap(px(4.)).child(bar()).child(bar())
    } else {
        div().child("▶")
    };
    div()
        .id(("media", id as usize))
        .mb_1()
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .py_2()
        .rounded(px(12.))
        .bg(tint)
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, click)
        .child(div().size(px(40.)).flex_none().flex().items_center().justify_center().rounded_full().bg(tint).child(icon))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .w(px(220.))
                .child(div().truncate().child(title))
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(12.))
                        .child(
                            div()
                                .absolute()
                                .top(px(4.))
                                .left_0()
                                .w_full()
                                .h(px(4.))
                                .rounded_full()
                                .bg(hsla(0., 0., 0.5, 0.35))
                                .child(div().h_full().rounded_full().bg(hsla(0., 0., 0.6, 1.0)).w(relative(part))),
                        )
                        .children(state.map(|_| seek_strip(seek))),
                )
                .child(div().text_xs().opacity(0.7).child(note)),
        )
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
    use super::{Duration, Source, demo_tone, open, progress};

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
