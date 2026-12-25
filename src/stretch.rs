//! Ускорение звука без изменения тона (SOLA): выход собирается из коротких кусков входа,
//! кусок берётся чуть раньше или позже расчётного места — там, где он лучше стыкуется с предыдущим.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU8, AtomicU64, Ordering},
    },
    time::Duration,
};

use rodio::{Source, source::SeekError};

/// Общее с плеером: скорость задаёт он, место в записи сообщает источник.
#[derive(Clone, Default)]
pub struct Dial {
    /// Скорость в десятых долях: от 5 до 25.
    speed: Arc<AtomicU8>,
    /// Место в исходной записи, микросекунды.
    at: Arc<AtomicU64>,
}

impl Dial {
    pub fn new(tenths: u8) -> Self {
        let dial = Self::default();
        dial.set_speed(tenths);
        dial
    }

    pub fn set_speed(&self, tenths: u8) {
        self.speed.store(tenths, Ordering::Relaxed);
    }

    pub fn position(&self) -> Duration {
        Duration::from_micros(self.at.load(Ordering::Relaxed))
    }
}

pub struct Stretch<S> {
    inner: S,
    dial: Dial,
    channels: usize,
    rate: u32,
    /// Половина куска в кадрах (15 мс): столько звука выходит за один шаг.
    hop: usize,
    /// Насколько далеко от расчётного места искать стык (8 мс).
    reach: usize,
    /// Прочитанный, но ещё нужный вход; чередованные каналы.
    input: Vec<f32>,
    /// Номер кадра записи, с которого начинается `input`.
    base: usize,
    /// Расчётное место следующего куска, в кадрах.
    pos: f64,
    /// Кадр, которым естественно продолжился бы уже сыгранный звук.
    tail: usize,
    out: Vec<f32>,
    next: usize,
}

impl<S: Source> Stretch<S> {
    pub fn new(inner: S, dial: Dial) -> Self {
        let channels = usize::from(inner.channels().get());
        let rate = inner.sample_rate().get();
        Self {
            hop: (rate as usize * 15 / 1000).max(1),
            reach: rate as usize * 8 / 1000,
            inner,
            dial,
            channels,
            rate,
            input: Vec::new(),
            base: 0,
            pos: 0.0,
            tail: 0,
            out: Vec::new(),
            next: 0,
        }
    }

    /// Дочитывает вход до кадра `end`; возвращает, до какого кадра он есть.
    fn fill(&mut self, end: usize) -> usize {
        while self.base + self.input.len() / self.channels < end {
            let before = self.input.len();
            self.input.extend(self.inner.by_ref().take(self.channels));
            if self.input.len() - before < self.channels {
                self.input.truncate(before);
                break;
            }
        }
        self.base + self.input.len() / self.channels
    }

    fn sample(&self, frame: usize, channel: usize) -> f32 {
        self.input[(frame - self.base) * self.channels + channel]
    }

    /// Насколько кусок с кадра `from` похож на продолжение сыгранного. Считаем через отсчёт: этого хватает.
    fn likeness(&self, from: usize) -> f32 {
        let (mut dot, mut power) = (0.0f32, 1e-9f32);
        for i in (0..self.hop).step_by(2) {
            let (a, b) = (self.sample(self.tail + i, 0), self.sample(from + i, 0));
            dot += a * b;
            power += b * b;
        }
        dot / power.sqrt()
    }

    /// Готовит следующие `hop` кадров выхода.
    fn step(&mut self) {
        self.out.clear();
        self.next = 0;
        let speed = f64::from(self.dial.speed.load(Ordering::Relaxed).clamp(5, 25)) / 10.0;
        let nominal = self.pos.round() as usize;
        let have = self.fill(self.tail.max(nominal + self.reach) + self.hop);
        let from = if speed == 1.0 {
            self.tail
        } else {
            let low = nominal.saturating_sub(self.reach).max(self.base);
            let high = (nominal + self.reach).min(have.saturating_sub(self.hop));
            if low > high || self.tail + self.hop > have {
                self.tail
            } else {
                let mut best = (low, f32::MIN);
                for from in (low..=high).step_by(2) {
                    let score = self.likeness(from);
                    if score > best.1 {
                        best = (from, score);
                    }
                }
                best.0
            }
        };
        // Конец записи: отдаём остаток, сколько есть.
        let len = self.hop.min(have.saturating_sub(from));
        for i in 0..len {
            let mix = i as f32 / self.hop as f32;
            for ch in 0..self.channels {
                let new = self.sample(from + i, ch);
                let old = if from != self.tail && self.tail + i < have { self.sample(self.tail + i, ch) } else { new };
                self.out.push(old + (new - old) * mix);
            }
        }
        self.tail = from + len;
        // При обычной скорости расчётное место идёт за сыгранным: переключение начнётся отсюда.
        self.pos = if speed == 1.0 { self.tail as f64 } else { self.pos + self.hop as f64 * speed };
        // За концом записи расчётное место не показываем.
        let at = (self.pos as u64).min(have as u64).saturating_mul(1_000_000) / u64::from(self.rate);
        self.dial.at.store(at, Ordering::Relaxed);
        // Всё раньше хвоста и окна поиска больше не нужно.
        let keep = self.tail.min((self.pos as usize).saturating_sub(self.reach));
        if keep > self.base {
            let drop = ((keep - self.base) * self.channels).min(self.input.len());
            self.input.drain(..drop);
            self.base += drop / self.channels;
        }
    }
}

impl<S: Source> Iterator for Stretch<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.next >= self.out.len() {
            self.step();
        }
        let sample = self.out.get(self.next).copied();
        self.next += 1;
        sample
    }
}

impl<S: Source> Source for Stretch<S> {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> rodio::ChannelCount {
        self.inner.channels()
    }
    fn sample_rate(&self) -> rodio::SampleRate {
        self.inner.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
    fn try_seek(&mut self, to: Duration) -> Result<(), SeekError> {
        self.inner.try_seek(to)?;
        let frame = (to.as_secs_f64() * f64::from(self.rate)) as usize;
        self.input.clear();
        self.out.clear();
        self.next = 0;
        (self.base, self.tail, self.pos) = (frame, frame, frame as f64);
        self.dial.at.store(to.as_micros() as u64, Ordering::Relaxed);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    // Не `*`: вместе с ним пришёл бы макрос `test` из gpui.
    use super::{Dial, Duration, Source, Stretch};
    use rodio::buffer::SamplesBuffer;
    use std::num::NonZero;

    fn tone(channels: u16, seconds: f32) -> SamplesBuffer {
        let samples: Vec<f32> = (0..(48_000.0 * seconds) as usize)
            .flat_map(|i| {
                let v = (i as f32 * 220.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5;
                std::iter::repeat_n(v, usize::from(channels))
            })
            .collect();
        SamplesBuffer::new(NonZero::new(channels).unwrap(), NonZero::new(48_000).unwrap(), samples)
    }

    #[test]
    fn normal_speed_changes_nothing() {
        let plain: Vec<f32> = tone(1, 0.5).collect();
        let same: Vec<f32> = Stretch::new(tone(1, 0.5), Dial::new(10)).collect();
        assert_eq!(plain, same);
    }

    #[test]
    fn faster_is_shorter_but_the_tone_stays() {
        for (tenths, channels) in [(15, 1), (20, 1), (20, 2)] {
            let dial = Dial::new(tenths);
            let out: Vec<f32> = Stretch::new(tone(channels, 3.0), dial.clone()).collect();
            let left: Vec<f32> = out.iter().step_by(usize::from(channels)).copied().collect();
            let seconds = left.len() as f32 / 48_000.0;
            assert!((seconds - 30.0 / f32::from(tenths)).abs() < 0.05, "{tenths}: {seconds}");
            // Переходы вверх через ноль — это периоды; их частота и есть высота тона.
            let periods = left.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
            let pitch = periods as f32 / seconds;
            assert!((pitch - 220.0).abs() < 4.0, "{tenths}: {pitch}");
            // Стыки без щелчков: соседние отсчёты синуса 220 Гц отличаются не больше чем на 0.015.
            let jump = left.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
            assert!(jump < 0.03, "{tenths}: {jump}");
            assert!((dial.position().as_secs_f32() - 3.0).abs() < 0.05);
        }
    }

    #[test]
    fn seek_and_speed_change_keep_the_place() {
        let dial = Dial::new(20);
        let mut s = Stretch::new(tone(1, 3.0), dial.clone());
        s.try_seek(Duration::from_secs(2)).unwrap();
        assert_eq!(dial.position(), Duration::from_secs(2));
        // Полсекунды выхода на двойной скорости — секунда записи, дальше на обычной остаётся ничего.
        assert_eq!(s.by_ref().take(12_000).count(), 12_000);
        assert!((dial.position().as_secs_f32() - 2.5).abs() < 0.05, "{:?}", dial.position());
        dial.set_speed(10);
        let rest = s.count() as f32 / 48_000.0;
        assert!((rest - 0.5).abs() < 0.05, "{rest}");
    }
}
