//! Голосовые: запись с микрофона и готовый для Telegram Ogg/Opus с «волной».

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::lang::tr;
use crate::model::Voice;

const RATE: u32 = 48_000;
/// Дольше не пишем: запись целиком лежит в памяти.
const MAX_SECONDS: usize = 30 * 60;
/// Короче этого — случайное нажатие.
const MIN_SECONDS: f32 = 0.7;
/// Столько отсчётов уровня Telegram хранит вместе с голосовым.
const WAVE_POINTS: usize = 100;

#[derive(Default)]
struct Captured {
    /// Один канал с частотой `rate`.
    samples: Vec<f32>,
    rate: u32,
    error: Option<String>,
}

pub struct Recorder {
    captured: Arc<Mutex<Captured>>,
    stop: Arc<AtomicBool>,
}

fn lock(c: &Mutex<Captured>) -> MutexGuard<'_, Captured> {
    c.lock().unwrap_or_else(|e| e.into_inner())
}

impl Recorder {
    /// `synthetic`: вместо микрофона — придуманный сигнал (демо-режим и тесты).
    pub fn start(synthetic: bool) -> Self {
        let captured: Arc<Mutex<Captured>> = Default::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (into, stopped) = (captured.clone(), stop.clone());
        std::thread::spawn(move || {
            if synthetic {
                generate(&into, &stopped);
            } else if let Err(e) = listen(&into, &stopped) {
                lock(&into).error = Some(format!("{e}"));
            }
        });
        Self { captured, stop }
    }

    pub fn seconds(&self) -> f32 {
        let c = lock(&self.captured);
        c.samples.len() as f32 / c.rate.max(1) as f32
    }

    /// Громкость последних отрезков по 0,1 секунды, от 0 до 1; старые слева.
    pub fn levels(&self, count: usize) -> Vec<f32> {
        let c = lock(&self.captured);
        let step = (c.rate / 10).max(1) as usize;
        let mut out: Vec<f32> = c.samples.rchunks_exact(step).take(count).map(peak).collect();
        out.resize(count, 0.0);
        out.reverse();
        out
    }

    pub fn error(&self) -> Option<String> {
        lock(&self.captured).error.clone()
    }

    /// Останавливает микрофон и отдаёт записанное: (отсчёты, частота).
    pub fn finish(self) -> (Vec<f32>, u32) {
        self.stop.store(true, Ordering::Relaxed);
        let mut c = lock(&self.captured);
        (std::mem::take(&mut c.samples), c.rate)
    }
}

/// Брошенная запись отпускает микрофон.
impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn push(into: &Mutex<Captured>, rate: u32, block: &[f32]) {
    let mut c = lock(into);
    c.rate = rate;
    if c.samples.len() < MAX_SECONDS * rate as usize {
        c.samples.extend_from_slice(block);
    }
}

/// Пропуск кусочка звука и подобное: запись идёт дальше. Windows сообщает о разрыве
/// почти всегда уже на первых отсчётах после включения микрофона.
fn survivable(kind: cpal::ErrorKind) -> bool {
    use cpal::ErrorKind as K;
    matches!(kind, K::Xrun | K::RealtimeDenied | K::DeviceChanged)
}

fn listen(into: &Arc<Mutex<Captured>>, stop: &AtomicBool) -> anyhow::Result<()> {
    use cpal::SampleFormat as F;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let device = cpal::default_host()
        .default_input_device()
        .ok_or_else(|| anyhow::anyhow!(tr("микрофон не найден", "no microphone found")))?;
    let config = device.default_input_config()?;
    let format = config.sample_format();
    let config = config.config();
    let stream = match format {
        F::F32 => open::<f32>(&device, config, into),
        F::I16 => open::<i16>(&device, config, into),
        F::I24 => open::<cpal::I24>(&device, config, into),
        F::I32 => open::<i32>(&device, config, into),
        F::U16 => open::<u16>(&device, config, into),
        F::U8 => open::<u8>(&device, config, into),
        _ => anyhow::bail!(tr("неизвестный формат звука у микрофона", "the microphone uses an unknown sample format")),
    }?;
    stream.play()?;
    let started = std::time::Instant::now();
    while !stop.load(Ordering::Relaxed) {
        {
            let c = lock(into);
            if c.error.is_some() {
                break;
            }
            if c.samples.is_empty() && started.elapsed() > Duration::from_secs(4) {
                anyhow::bail!(tr("микрофон не передаёт звук", "the microphone sends no sound"));
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

fn open<T>(device: &cpal::Device, config: cpal::StreamConfig, into: &Arc<Mutex<Captured>>) -> anyhow::Result<cpal::Stream>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    use cpal::Sample;
    use cpal::traits::DeviceTrait;
    let channels = usize::from(config.channels).max(1);
    let rate = config.sample_rate;
    let (data, failed) = (into.clone(), into.clone());
    let stream = device.build_input_stream(
        config,
        move |input: &[T], _: &cpal::InputCallbackInfo| {
            let block: Vec<f32> = input
                .chunks_exact(channels)
                .map(|frame| frame.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / channels as f32)
                .collect();
            push(&data, rate, &block);
        },
        move |e: cpal::Error| {
            if !survivable(e.kind()) {
                lock(&failed).error = Some(e.to_string());
            }
        },
        None,
    )?;
    Ok(stream)
}

fn generate(into: &Mutex<Captured>, stop: &AtomicBool) {
    let mut t = 0u32;
    while !stop.load(Ordering::Relaxed) {
        let block: Vec<f32> = (0..RATE / 50)
            .map(|_| {
                t += 1;
                let s = t as f32 / RATE as f32;
                // Тон, громкость которого волнами растёт и спадает.
                (s * 440.0 * std::f32::consts::TAU).sin() * 0.2 * (s * 4.0).sin().abs()
            })
            .collect();
        push(into, RATE, &block);
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn peak(block: &[f32]) -> f32 {
    block.iter().fold(0.0f32, |m, s| m.max(s.abs())).min(1.0)
}

fn resample(samples: &[f32], from: u32) -> Vec<f32> {
    if from == RATE || from == 0 {
        return samples.to_vec();
    }
    let n = (samples.len() as u64 * u64::from(RATE) / u64::from(from)) as usize;
    (0..n)
        .map(|i| {
            let at = i as f64 * f64::from(from) / f64::from(RATE);
            let (a, part) = (at as usize, at.fract() as f32);
            let x = samples.get(a).copied().unwrap_or(0.0);
            let y = samples.get(a + 1).copied().unwrap_or(x);
            x + (y - x) * part
        })
        .collect()
}

/// «Волна» Telegram: 100 уровней по 5 бит подряд, младшие биты вперёд.
fn waveform(samples: &[f32]) -> Vec<u8> {
    let peaks: Vec<f32> = (0..WAVE_POINTS)
        .map(|i| peak(&samples[i * samples.len() / WAVE_POINTS..(i + 1) * samples.len() / WAVE_POINTS]))
        .collect();
    let top = peaks.iter().copied().fold(0.0f32, f32::max);
    let mut out = vec![0u8; (WAVE_POINTS * 5).div_ceil(8)];
    for (i, p) in peaks.iter().enumerate() {
        let value = if top > 0.0 { (p / top * 31.0).round() as u16 } else { 0 };
        let (byte, shift) = (i * 5 / 8, i * 5 % 8);
        let bits = value << shift;
        out[byte] |= bits as u8;
        if let Some(next) = out.get_mut(byte + 1) {
            *next |= (bits >> 8) as u8;
        }
    }
    out
}

fn ogg_opus(samples: &[f32]) -> anyhow::Result<Vec<u8>> {
    const FRAME: usize = RATE as usize / 50;
    let mut encoder = opus_pure::OpusEncoder::new(RATE as i32, 1, opus_pure::Application::Voip)?;
    encoder.bitrate_bps = 32_000;
    let head = opus_pure::OpusHead::for_encoder(&encoder, RATE);
    let pre_skip = head.pre_skip as usize;
    let mut out = Vec::new();
    let mut writer = opus_pure::OggOpusWriter::new(&mut out, head)?;
    let mut packet = vec![0u8; opus_pure::MAX_PACKET_BYTES];
    let mut pcm = [0.0f32; FRAME];
    // С запасом на задержку кодера, иначе пропадёт конец записи.
    for i in 0..(samples.len() + pre_skip).div_ceil(FRAME) {
        for (j, s) in pcm.iter_mut().enumerate() {
            *s = samples.get(i * FRAME + j).copied().unwrap_or(0.0);
        }
        let n = encoder.encode(&pcm, FRAME, &mut packet)?;
        writer.write_packet(&packet[..n])?;
    }
    writer.finish()?;
    Ok(out)
}

/// Готовит файл голосового. Долгая работа: не в потоке окна.
pub fn save(samples: Vec<f32>, rate: u32) -> anyhow::Result<Voice> {
    let samples = resample(&samples, rate);
    let seconds = samples.len() as f32 / RATE as f32;
    if seconds < MIN_SECONDS {
        anyhow::bail!(tr("запись слишком короткая", "the recording is too short"));
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let path = crate::outgoing::temp_media().join(format!("voice-{}-{stamp}.ogg", std::process::id()));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::vault::write(&path, &ogg_opus(&samples)?)?;
    Ok(Voice { path, seconds: seconds.round().max(1.0) as u32, waveform: waveform(&samples) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(wave: &[u8], i: usize) -> u8 {
        let (byte, shift) = (i * 5 / 8, i * 5 % 8);
        let two = u16::from(wave[byte]) | (u16::from(wave.get(byte + 1).copied().unwrap_or(0)) << 8);
        (two >> shift) as u8 & 31
    }

    #[test]
    fn waveform_is_packed_as_telegram_reads_it() {
        // Первая половина тихая, вторая громкая.
        let samples: Vec<f32> = (0..1000).map(|i| if i < 500 { 0.1 } else { -0.5 }).collect();
        let wave = waveform(&samples);
        assert_eq!(wave.len(), 63);
        assert!((0..50).all(|i| level(&wave, i) == 6));
        assert!((50..100).all(|i| level(&wave, i) == 31));
    }

    #[test]
    fn recorded_signal_becomes_playable_voice() {
        // Частота микрофона не 48 кГц: запись пересчитывается.
        let samples: Vec<f32> = (0..44_100 * 2).map(|i| (i as f32 * 0.0627).sin() * 0.2).collect();
        let voice = save(samples, 44_100).unwrap();
        assert_eq!(voice.seconds, 2);
        // На диске запись зашифрована.
        assert!(crate::vault::is_sealed(&voice.path));
        let mut reader = opus_pure::OggOpusReader::new(std::io::BufReader::new(crate::vault::open(&voice.path).unwrap())).unwrap();
        let packets = reader.packets().map(Result::unwrap).count();
        let _ = std::fs::remove_file(&voice.path);
        assert!((100..=102).contains(&packets), "{packets}");
    }

    #[test]
    fn a_gap_in_the_sound_does_not_end_the_recording() {
        assert!(survivable(cpal::ErrorKind::Xrun));
        assert!(!survivable(cpal::ErrorKind::DeviceNotAvailable));
        assert!(!survivable(cpal::ErrorKind::StreamInvalidated));
    }

    #[test]
    fn a_tap_is_not_a_voice_message() {
        assert!(save(vec![0.0; 4800], 48_000).is_err());
    }

    #[test]
    fn recorder_collects_the_test_signal() {
        let recorder = Recorder::start(true);
        // Не по часам: на занятой машине поток записи запускается не сразу.
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while recorder.seconds() <= 0.1 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(recorder.seconds() > 0.1);
        assert!(recorder.levels(4).iter().any(|l| *l > 0.0));
        let (samples, rate) = recorder.finish();
        assert!(!samples.is_empty() && rate == RATE);
    }
}
